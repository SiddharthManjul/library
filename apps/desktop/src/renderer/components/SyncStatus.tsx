import { useState } from 'react'
import { type SyncView, syncLabel } from '../sync-status'

/** The scope badge in the status bar; it opens the sync status panel. */
export function ScopeBadge({ sync }: { sync: SyncView }) {
  const [open, setOpen] = useState(false)
  const l = syncLabel(sync)
  return (
    <span className="scope-badge-wrap">
      <button type="button" className={`status status-${l.tone} scope-badge`} aria-expanded={open} aria-controls="sync-panel" onClick={() => setOpen((o) => !o)}>
        <span className="dot" aria-hidden="true" />
        {l.text}
      </button>
      {open ? <SyncPanel sync={sync} /> : null}
    </span>
  )
}

export function SyncPanel({ sync }: { sync: SyncView }) {
  return (
    <div id="sync-panel" className="sync-panel" role="dialog" aria-label="Sync status">
      <h2 className="sync-panel-title">Sync status</h2>
      {sync.state !== 'ready' ? (
        <p className="sync-panel-empty">{syncLabel(sync).text}</p>
      ) : sync.scopes.length === 0 ? (
        <p className="sync-panel-empty">Nothing synced to this computer yet.</p>
      ) : (
        <table className="sync-table">
          <thead>
            <tr>
              <th scope="col">Scope</th>
              <th scope="col">Changes applied</th>
              <th scope="col">Key</th>
              <th scope="col">State</th>
            </tr>
          </thead>
          <tbody>
            {sync.scopes.map((s) => (
              <tr key={s.scopeId}>
                <td className="mono">{s.scopeId.slice(0, 8)}</td>
                <td>{s.appliedSeq ?? 'none'}</td>
                <td>v{s.keyVersion}</td>
                <td>{s.healthy ? 'Verified' : 'Needs repair'}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  )
}
