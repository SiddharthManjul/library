import { lazy, Suspense } from 'react'
import type { LibraryBridge } from '../../shared/bridge'
import { Icon } from '../icons/Icon'
import type { Workbench } from '../workbench'
import { EmptyState } from './EmptyState'

// Monaco is large; it loads the first time a file is opened.
const CodeEditor = lazy(() => import('./CodeEditor'))

const base = (p: string) => p.split('/').pop() ?? p

/** Editor tabs over the code editor. */
export function EditorArea({ bridge, wb }: { bridge: LibraryBridge; wb: Workbench }) {
  if (!wb.workspace) {
    return (
      <div className="editor-welcome">
        <EmptyState title="Open a project">Pick a folder to edit its files, run a terminal in it and work with a coding agent.</EmptyState>
        <button type="button" className="btn btn-primary" onClick={wb.pick}>
          Open folder
        </button>
        {wb.error ? (
          <p className="brain-error" role="alert">
            {wb.error}
          </p>
        ) : null}
      </div>
    )
  }
  if (wb.tabs.length === 0) {
    return <EmptyState title={wb.workspace.name}>Open a file from the explorer. Ask the agent on the right to change the code.</EmptyState>
  }
  const close = (path: string) => {
    if (wb.dirty.has(path) && !window.confirm(`${base(path)} has unsaved changes. Close it anyway?`)) return
    wb.close(path)
  }
  return (
    <div className="editor-area">
      <div className="tabs" role="tablist" aria-label="Open files">
        {wb.tabs.map((p) => (
          <div key={p} className={`tab${wb.active === p ? ' tab-active' : ''}`} title={p}>
            <button type="button" role="tab" aria-selected={wb.active === p} className="tab-label" onClick={() => wb.select(p)} onAuxClick={(e) => e.button === 1 && close(p)}>
              {base(p)}
              {wb.dirty.has(p) ? <span className="tab-dirty" aria-label="unsaved" /> : null}
            </button>
            <button type="button" className="tab-close" aria-label={`Close ${base(p)}`} onClick={() => close(p)}>
              <Icon name="close" size={14} />
            </button>
          </div>
        ))}
      </div>
      <Suspense fallback={<EmptyState title="Loading the editor" />}>
        <CodeEditor bridge={bridge} wb={wb} />
      </Suspense>
    </div>
  )
}
