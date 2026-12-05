import { useEffect, useState } from 'react'
import type { LibraryBridge } from '../shared/bridge'

export type ScopeSync = { scopeId: string; appliedSeq: number | null; healthy: boolean; keyVersion: number }
export type SyncView = { state: 'loading' } | { state: 'unavailable' } | { state: 'ready'; scopes: ScopeSync[] }

/** Reads `local.sync_status` now and every 10 seconds while a member is signed in. */
export function useSyncStatus(bridge: LibraryBridge, enabled: boolean, everyMs = 10_000): SyncView {
  const [view, setView] = useState<SyncView>({ state: 'loading' })
  useEffect(() => {
    if (!enabled) return
    let live = true
    const read = async () => {
      try {
        const r = (await bridge.invoke('local.sync_status')) as { scopes?: Array<Record<string, unknown>> }
        const scopes = (r.scopes ?? []).map((s) => ({
          scopeId: String(s.scope_id ?? ''),
          appliedSeq: typeof s.applied_seq === 'number' ? s.applied_seq : null,
          healthy: s.healthy === true,
          keyVersion: typeof s.key_version === 'number' ? s.key_version : 0,
        }))
        if (live) setView({ state: 'ready', scopes })
      } catch {
        if (live) setView({ state: 'unavailable' })
      }
    }
    void read()
    const t = setInterval(read, everyMs)
    return () => {
      live = false
      clearInterval(t)
    }
  }, [bridge, enabled, everyMs])
  return view
}

/** The badge's words and tone. A colour never stands alone. */
export function syncLabel(v: SyncView): { text: string; tone: 'good' | 'warn' | 'critical' } {
  if (v.state !== 'ready') return { text: v.state === 'loading' ? 'Opening local brain' : 'Local brain locked', tone: 'warn' }
  const broken = v.scopes.filter((s) => !s.healthy).length
  if (broken > 0) return { text: `${broken} ${broken === 1 ? 'scope needs' : 'scopes need'} repair`, tone: 'critical' }
  const n = v.scopes.length
  return { text: n === 0 ? 'No scopes synced yet' : `${n} ${n === 1 ? 'scope' : 'scopes'} synced`, tone: n === 0 ? 'warn' : 'good' }
}
