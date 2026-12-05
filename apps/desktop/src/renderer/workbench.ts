import { useCallback, useEffect, useRef, useState } from 'react'
import type { LibraryBridge, WorkspaceInfo } from '../shared/bridge'

export function errorText(err: unknown): string {
  const m = err instanceof Error ? err.message : String(err)
  return m.replace(/^Error invoking remote method '[^']+': /, '').replace(/^Error: /, '')
}

/** A signal that files changed on disk (an agent edited them), so open editors and the explorer reload. */
export interface Changed {
  paths: string[]
  n: number
}

export interface Workbench {
  workspace: WorkspaceInfo | null
  error: string | null
  pick(): void
  tabs: string[]
  active: string | null
  dirty: ReadonlySet<string>
  open(path: string): void
  select(path: string): void
  close(path: string): void
  setDirty(path: string, dirty: boolean): void
  changed: Changed
  filesChanged(paths: string[]): void
}

/** The open project, its editor tabs, and which files have unsaved edits. */
export function useWorkbench(bridge: LibraryBridge, enabled: boolean): Workbench {
  const [workspace, setWorkspace] = useState<WorkspaceInfo | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [tabs, setTabs] = useState<string[]>([])
  const [active, setActive] = useState<string | null>(null)
  const [dirty, setDirtySet] = useState<ReadonlySet<string>>(new Set())
  const [changed, setChanged] = useState<Changed>({ paths: [], n: 0 })

  const rootRef = useRef<string | null>(null)
  const opened = useCallback((info: WorkspaceInfo | null) => {
    if (!info) return
    if (rootRef.current !== info.root) {
      setTabs([])
      setActive(null)
      setDirtySet(new Set())
    }
    rootRef.current = info.root
    setWorkspace(info)
  }, [])

  useEffect(() => {
    if (!enabled) return
    bridge.workspace('restore').then(opened, () => undefined)
  }, [bridge, enabled, opened])

  const pick = useCallback(() => {
    setError(null)
    bridge.workspace('pick').then(opened, (e: unknown) => setError(errorText(e)))
  }, [bridge, opened])

  const open = useCallback((path: string) => {
    setTabs((t) => (t.includes(path) ? t : [...t, path]))
    setActive(path)
  }, [])

  const close = useCallback((path: string) => {
    setTabs((t) => {
      const i = t.indexOf(path)
      const next = t.filter((p) => p !== path)
      setActive((a) => (a === path ? (next[Math.min(i, next.length - 1)] ?? null) : a))
      return next
    })
    setDirtySet((d) => {
      const n = new Set(d)
      n.delete(path)
      return n
    })
  }, [])

  const setDirty = useCallback((path: string, isDirty: boolean) => {
    setDirtySet((d) => {
      if (d.has(path) === isDirty) return d
      const n = new Set(d)
      if (isDirty) n.add(path)
      else n.delete(path)
      return n
    })
  }, [])

  const filesChanged = useCallback((paths: string[]) => setChanged((c) => ({ paths, n: c.n + 1 })), [])

  return { workspace, error, pick, tabs, active, dirty, open, select: setActive, close, setDirty, changed, filesChanged }
}
