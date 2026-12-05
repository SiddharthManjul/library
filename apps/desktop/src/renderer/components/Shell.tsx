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
import { useAgentSession } from '../agent-session'
import { initialLayout, layoutReducer } from '../state/layout'
import { useWorkbench } from '../workbench'

// xterm loads when the terminal is first shown.
const TerminalView = lazy(() => import('./TerminalView'))

function modifierFor(platform: string): string {
  return platform === 'darwin' ? '⌘' : 'Ctrl'
}

export function Shell({ node, bridge }: { node: NodeView; bridge: LibraryBridge }) {
  const live = node.phase === 'ready' && node.session.state === 'signed_in' && !bridge.previewShell
  const sync = useSyncStatus(bridge, node.phase === 'ready' && node.session.state === 'signed_in')
  const wb = useWorkbench(bridge, live)
  const agent = useAgentSession(bridge, wb.workspace?.root ?? null, wb.filesChanged)
  const platform = bridge.platform
  const [layout, dispatch] = useReducer(layoutReducer, initialLayout)
  const [mode, setMode] = useState<Mode>('workspace')
  const [view, setView] = useState('explorer')

  const modifier = modifierFor(platform)
  const current = ALL_VIEWS.find((v) => v.id === view) ?? ALL_VIEWS[0]!
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const mod = platform === 'darwin' ? e.metaKey : e.ctrlKey
      if (!mod) return
      if (e.code === 'KeyB' && e.altKey) dispatch({ type: 'toggle', pane: 'agent' })
      else if (e.code === 'KeyB') dispatch({ type: 'toggle', pane: 'sidebar' })
      else if (e.code === 'KeyJ' || e.code === 'Backquote') dispatch({ type: 'toggle', pane: 'panel' })
      else return
      e.preventDefault()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [platform])
  const { sidebar, panel, agent: agentPane } = layout
  // A terminal starts the first time the panel opens with a project, and keeps running while it is hidden.
  const [terminalRoot, setTerminalRoot] = useState<string | null>(null)
  const root = wb.workspace?.root ?? null
  if (panel.open && root && terminalRoot !== root) setTerminalRoot(root)
  const terminalWanted = root !== null && terminalRoot === root
  const sidebarBody =
    view === 'explorer' && !bridge.previewShell ? (
      <Explorer bridge={bridge} wb={wb} />
    ) : view === 'brain' ? (
      <EmptyState title="Company brain">Search and ask about your company in the main area.</EmptyState>
    ) : (
      <EmptyState title="Nothing here yet">This view is not built yet.</EmptyState>
    )

  const main =
    mode === 'agent' ? (
      bridge.previewShell ? (
        <EmptyState title="No agent running">Agents show up here once a task starts.</EmptyState>
      ) : (
        <div className="agent-main">
          <AgentPanel agent={agent} hasWorkspace={!!wb.workspace} />
        </div>
      )
    ) : bridge.previewShell ? (
      <EmptyState title="Nothing is open">Open a file or start a task to begin.</EmptyState>
    ) : view === 'brain' ? (
      <BrainView bridge={bridge} />
    ) : (
      <EditorArea bridge={bridge} wb={wb} />
    )

  const showPanel = panel.open || terminalWanted
  return (
    <div className="shell">
      <TopBar mode={mode} onMode={setMode} layout={layout} onToggle={(pane) => dispatch({ type: 'toggle', pane })} signedIn modifier={modifier} bridge={bridge} />
      <div className="body">
        <ActivityBar active={view} onSelect={setView} />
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
                  <h2 className="pane-title">TERMINAL</h2>
                  <button type="button" className="btn btn-quiet" onClick={() => dispatch({ type: panel.maximised ? 'restorePanel' : 'maximisePanel' })}>
                    {panel.maximised ? 'Restore panel' : 'Maximise panel'}
                  </button>
                </div>
                {terminalWanted && wb.workspace ? (
                  <Suspense fallback={<EmptyState title="Starting the terminal" />}>
                    <TerminalView bridge={bridge} root={wb.workspace.root} />
                  </Suspense>
                ) : (
                  <EmptyState title="No terminal open">{bridge.previewShell ? undefined : 'Open a folder to start a terminal in it.'}</EmptyState>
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
              {bridge.previewShell ? (
                <EmptyState title="No agent running">Agents show up here once a task starts.</EmptyState>
              ) : mode === 'agent' ? (
                <EmptyState title="Agent view">The conversation is in the main area.</EmptyState>
              ) : (
                <AgentPanel agent={agent} hasWorkspace={!!wb.workspace} />
              )}
            </aside>
          </>
        ) : null}
      </div>
      <StatusBar crumb={['Library', ...(wb.workspace ? [wb.workspace.name] : []), ...(wb.active ? [wb.active] : [current.label])]} node={node} sync={sync} />
    </div>
  )
}
