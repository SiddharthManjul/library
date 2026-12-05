import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import type { LibraryBridge } from '../../shared/bridge'
import { Icon } from '../icons/Icon'
import { errorText, type Workbench } from '../workbench'
import { EmptyState } from './EmptyState'

interface Entry {
  name: string
  path: string
  kind: 'dir' | 'file'
}
type Listing = Entry[] | 'loading' | { error: string }

/** The open project's files. Folders load when they are first expanded. */
export function Explorer({ bridge, wb }: { bridge: LibraryBridge; wb: Workbench }) {
  const [lists, setLists] = useState<Record<string, Listing>>({})
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set())
  const root = wb.workspace?.root ?? null

  // A new project starts collapsed.
  const [shown, setShown] = useState(root)
  if (shown !== root) {
    setShown(root)
    setLists({})
    setExpanded(new Set())
  }

  const load = useCallback(
    (path: string) => {
      bridge.invoke('local.fs.list', { path }).then(
        (r) => setLists((l) => ({ ...l, [path]: (r as { entries: Entry[] }).entries })),
        (e: unknown) => setLists((l) => ({ ...l, [path]: { error: errorText(e) } })),
      )
    },
    [bridge],
  )

  useEffect(() => {
    if (root) load('')
  }, [root, load])

  const refresh = useCallback(() => {
    load('')
    for (const p of expanded) load(p)
  }, [expanded, load])

  // Files the agent touched may be new: reload what is shown, once per change.
  const refreshRef = useRef(refresh)
  useEffect(() => {
    refreshRef.current = refresh
  })
  const changes = wb.changed.n
  useEffect(() => {
    if (changes > 0) refreshRef.current()
  }, [changes])

  if (!wb.workspace) {
    return (
      <div className="explorer-empty">
        <EmptyState title="No folder open">Open a project folder to browse and edit its files.</EmptyState>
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

  const toggle = (path: string) => {
    setExpanded((s) => {
      const n = new Set(s)
      if (n.has(path)) n.delete(path)
      else {
        n.add(path)
        const l = lists[path]
        // Load the first time, and again after a failed load.
        if (!l || (l !== 'loading' && !Array.isArray(l))) {
          setLists((all) => ({ ...all, [path]: 'loading' }))
          load(path)
        }
      }
      return n
    })
  }

  const rows = (path: string, depth: number): ReactNode => {
    const l = lists[path]
    if (!l || l === 'loading') return <li className="tree-note" style={{ paddingLeft: 12 + depth * 12 }}>Loading…</li>
    if (!Array.isArray(l)) return <li className="tree-note" style={{ paddingLeft: 12 + depth * 12 }}>{l.error}</li>
    if (l.length === 0 && depth > 0) return <li className="tree-note" style={{ paddingLeft: 12 + depth * 12 }}>Empty</li>
    return l.map((e) => {
      const open = expanded.has(e.path)
      return (
        <li key={e.path} role="treeitem" aria-expanded={e.kind === 'dir' ? open : undefined} aria-selected={wb.active === e.path}>
          <button
            type="button"
            className={`tree-row${wb.active === e.path ? ' tree-active' : ''}`}
            style={{ paddingLeft: 8 + depth * 12 }}
            title={e.path}
            onClick={() => (e.kind === 'dir' ? toggle(e.path) : wb.open(e.path))}
          >
            <span className="tree-chevron">{e.kind === 'dir' ? <Icon name={open ? 'chevronDown' : 'chevronRight'} size={14} /> : null}</span>
            <Icon name={e.kind === 'dir' ? 'folder' : 'file'} size={15} />
            <span className="tree-name">{e.name}</span>
            {wb.dirty.has(e.path) ? <span className="tree-dirty" aria-label="unsaved" /> : null}
          </button>
          {e.kind === 'dir' && open ? (
            <ul role="group" className="tree-list">
              {rows(e.path, depth + 1)}
            </ul>
          ) : null}
        </li>
      )
    })
  }

  return (
    <div className="explorer">
      <div className="explorer-head">
        <span className="explorer-name" title={wb.workspace.root}>
          {wb.workspace.name}
        </span>
        <button type="button" className="icon-btn" aria-label="Refresh explorer" title="Refresh" onClick={refresh}>
          <Icon name="refresh" size={16} />
        </button>
        <button type="button" className="icon-btn" aria-label="Open another folder" title="Open folder" onClick={wb.pick}>
          <Icon name="folder" size={16} />
        </button>
      </div>
      <ul className="tree-list tree-root" role="tree" aria-label="Files">
        {rows('', 0)}
      </ul>
    </div>
  )
}
