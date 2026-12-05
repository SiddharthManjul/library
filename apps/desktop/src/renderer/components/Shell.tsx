import { BrainView } from './BrainView'
import { useSyncStatus } from '../sync-status'
import { lazy, Suspense, useEffect, useReducer, useState } from 'react'
import { ActivityBar, ALL_VIEWS } from './ActivityBar'
import { AgentPanel } from './AgentPanel'
import { EditorArea } from './EditorArea'
import { EmptyState } from './EmptyState'
import { Explorer } from './Explorer'
import { Resizer } from './Resizer'
import { StatusBar } from './StatusBar'
import { TopBar, type Mode } from './TopBar'
import type { NodeView } from '../node-session'
import type { LibraryBridge } from '../../shared/bridge'
import { useAgentSession, type AgentSession } from '../agent-session'
import { initialLayout, layoutReducer } from '../state/layout'
import { useWorkbench, type Workbench } from '../workbench'

// xterm loads when the terminal is first shown.
const TerminalView = lazy(() => import('./TerminalView'))

function modifierFor(platform: string): string {
  return platform === 'darwin' ? '⌘' : 'Ctrl'
}

interface ShellProps {
  node: NodeView
  bridge: LibraryBridge
}

export function Shell({ node, bridge }: ShellProps) {
  if (!bridge.previewShell && node.phase === 'ready' && node.session.state === 'signed_in' && node.info.programming_workspace === true) {
    return <ProgrammingShell key={`${node.session.tenant_id}/${node.session.user_id}`} node={node} bridge={bridge} />
  }
  return <ShellLayout node={node} bridge={bridge} />
}

// Keep folder restoration, provider discovery and event subscriptions inside the opt-in lifetime.
function ProgrammingShell({ node, bridge }: ShellProps) {
  const wb = useWorkbench(bridge)
  const agent = useAgentSession(bridge, wb.workspace?.root ?? null, wb.filesChanged)
  return <ShellLayout node={node} bridge={bridge} coding={{ wb, agent }} />
}

function ShellLayout({ node, bridge, coding }: ShellProps & { coding?: { wb: Workbench; agent: AgentSession } }) {
  const sync = useSyncStatus(bridge, !bridge.previewShell && node.phase === 'ready' && node.session.state === 'signed_in')
  const programming = !!coding
  const wb = coding?.wb
  const platform = bridge.platform
  const [layout, dispatch] = useReducer(layoutReducer, initialLayout)
  const [mode, setMode] = useState<Mode>('workspace')
  const [view, setView] = useState(programming ? 'explorer' : 'brain')

  const modifier = modifierFor(platform)
  const current = ALL_VIEWS.find((v) => v.id === view)!
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = platform === 'darwin' ? e.metaKey : e.ctrlKey
      if (!mod) return
      if (e.code === 'KeyB' && e.altKey) dispatch({ type: 'toggle', pane: 'agent' })
      else if (e.code === 'KeyB') dispatch({ type: 'toggle', pane: 'sidebar' })
      else if (e.code === 'KeyJ' || (programming && e.code === 'Backquote')) dispatch({ type: 'toggle', pane: 'panel' })
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [platform, programming])
  const { sidebar, panel, agent: agentPane } = layout
  // A terminal starts the first time the panel opens with a project, and keeps running while it is hidden.
  const [terminalRoot, setTerminalRoot] = useState<string | null>(null)
  const root = wb?.workspace?.root ?? null
  if (panel.open && root && terminalRoot !== root) setTerminalRoot(root)
  const terminalWanted = root !== null && terminalRoot === root
  const sidebarBody =
    view === 'explorer' && wb ? (
      <Explorer bridge={bridge} wb={wb} />
    ) : view === 'brain' ? (
      <EmptyState title="Company brain">Search and ask about your company in the main area.</EmptyState>
    ) : (
      <EmptyState title="Nothing here yet">This view is not built yet.</EmptyState>
    )

  const agentBody = coding ? (
    <AgentPanel agent={coding.agent} hasWorkspace={!!coding.wb.workspace} />
  ) : (
    <EmptyState title="No agent running">Shared agent tasks are not available yet.</EmptyState>
  )
  const main =
    mode === 'agent' ? (
      <div className="agent-main">{agentBody}</div>
    ) : bridge.previewShell ? (
      <EmptyState title="Preview">Sign in to use Library.</EmptyState>
    ) : view === 'brain' ? (
      <BrainView bridge={bridge} />
    ) : view === 'explorer' && wb ? (
      <EditorArea bridge={bridge} wb={wb} />
    ) : (
      <EmptyState title={current.label}>This view is not built yet.</EmptyState>
    )

  const showPanel = panel.open || terminalWanted
  return (
    <div className="shell">
      <TopBar mode={mode} onMode={setMode} layout={layout} onToggle={(pane) => dispatch({ type: 'toggle', pane })} signedIn programming={programming} modifier={modifier} bridge={bridge} />
      <div className="body">
        <ActivityBar programming={programming} active={view} onSelect={(id) => {
          setView(id)
          setMode('workspace')
        }} />
        {sidebar.open ? (
          <>
            <aside className="sidebar pane" style={{ width: sidebar.size }} aria-label={`${current.label} sidebar`}>
              <h2 className="pane-title">{current.label.toUpperCase()}</h2>
              {sidebarBody}
            </aside>
            <Resizer pane="sidebar" label="Resize sidebar" size={sidebar.size} axis="x" grow={1} onResize={(size) => dispatch({ type: 'resize', pane: 'sidebar', size })} />
          </>
        ) : null}
        <div className="center">
          {!(panel.open && panel.maximised) ? (
            <main className="workspace pane" aria-label={mode === 'agent' ? 'Agent' : 'Workspace'}>
              {main}
            </main>
          ) : null}
          {showPanel ? (
            <>
              {panel.open && !panel.maximised ? <Resizer pane="panel" label="Resize panel" size={panel.size} axis="y" grow={-1} onResize={(size) => dispatch({ type: 'resize', pane: 'panel', size })} /> : null}
              <section className={`panel pane${panel.maximised ? ' panel-max' : ''}`} hidden={!panel.open} style={panel.maximised ? undefined : { height: panel.size }} aria-label="Panel">
                <div className="panel-head">
                  <h2 className="pane-title">{programming ? 'TERMINAL' : 'PANEL'}</h2>
                  <button type="button" className="btn btn-quiet" onClick={() => dispatch({ type: panel.maximised ? 'restorePanel' : 'maximisePanel' })}>
                    {panel.maximised ? 'Restore panel' : 'Maximise panel'}
                  </button>
                </div>
                {terminalWanted && root ? (
                  <Suspense fallback={<EmptyState title="Starting the terminal" />}>
                    <TerminalView bridge={bridge} root={root} />
                  </Suspense>
                ) : programming ? (
                  <EmptyState title="No terminal open">Open a folder to start a terminal in it.</EmptyState>
                ) : (
                  <EmptyState title="Nothing to show in this panel" />
                )}
              </section>
            </>
          ) : null}
        </div>
        {agentPane.open ? (
          <>
            <Resizer pane="agent" label="Resize agent pane" size={agentPane.size} axis="x" grow={-1} onResize={(size) => dispatch({ type: 'resize', pane: 'agent', size })} />
            <aside className="agent pane" style={{ width: agentPane.size }} aria-label="Agent pane">
              <h2 className="pane-title">AGENT</h2>
              {mode === 'agent' ? (
                <EmptyState title="Agent view">The agent view is open in the main area.</EmptyState>
              ) : (
                agentBody
              )}
            </aside>
          </>
        ) : null}
      </div>
      <StatusBar crumb={['Library', ...(wb?.workspace ? [wb.workspace.name] : []), view === 'explorer' && wb?.active ? wb.active : current.label]} node={node} sync={sync} programming={programming} />
    </div>
  )
}
