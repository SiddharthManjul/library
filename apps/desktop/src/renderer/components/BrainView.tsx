import { useState } from 'react'
import type { LibraryBridge } from '../../shared/bridge'
import { errorText } from '../workbench'

type Slice = { id: string; kind: string; text: string; source: Record<string, unknown> | null; score: number }

/** Search and ask the company brain: everything comes from this computer's replicas, with its sources. */
export function BrainView({ bridge }: { bridge: LibraryBridge }) {
  const [q, setQ] = useState('')
  const [slices, setSlices] = useState<Slice[] | null>(null)
  const [answer, setAnswer] = useState<{ text: string; citations: Slice[] } | null>(null)
  const [busy, setBusy] = useState<'search' | 'ask' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const run = async (what: 'search' | 'ask') => {
    if (!q.trim()) return
    setBusy(what)
    setError(null)
    try {
      if (what === 'search') {
        const r = (await bridge.invoke('local.context', { query: q, k: 10 })) as { slices: Slice[] }
        setSlices(r.slices)
        setAnswer(null)
      } else {
        const r = (await bridge.invoke('local.ask', { question: q })) as { answer: string; citations: Slice[] }
        setAnswer({ text: r.answer, citations: r.citations })
      }
    } catch (err) {
      setError(errorText(err))
    } finally {
      setBusy(null)
    }
  }
  return (
    <section className="brain" aria-label="Company brain">
      <header className="brain-head">
        <h2 className="pane-title">COMPANY BRAIN</h2>
        <button type="button" className="btn btn-ghost" onClick={() => void bridge.invoke('session.sign_out')}>
          Sign out
        </button>
      </header>
      <form
        className="brain-form"
        onSubmit={(e) => {
          e.preventDefault()
          void run('search')
        }}
      >
        <input className="brain-input" type="search" aria-label="Search or ask" placeholder="Search or ask, for example: what is blocking the payments migration?" value={q} onChange={(e) => setQ(e.target.value)} />
        <button type="submit" className="btn" disabled={busy !== null}>
          {busy === 'search' ? 'Searching' : 'Search'}
        </button>
        <button type="button" className="btn btn-primary" disabled={busy !== null} onClick={() => void run('ask')}>
          {busy === 'ask' ? 'Thinking' : 'Ask'}
        </button>
      </form>
      {error ? (
        <p className="brain-error" role="alert">
          {error}
        </p>
      ) : null}
      {answer ? (
        <article className="brain-answer" aria-label="Answer">
          <p>{answer.text}</p>
          <p className="brain-meta">From external sources. {answer.citations.length} cited.</p>
          <ol className="brain-list">
            {answer.citations.map((c) => (
              <li key={c.id}>{c.text}</li>
            ))}
          </ol>
        </article>
      ) : null}
      {slices ? (
        slices.length === 0 ? (
          <p className="brain-meta">Nothing on this computer matches.</p>
        ) : (
          <ol className="brain-list" aria-label="Results">
            {slices.map((s) => (
              <li key={s.id}>
                <span className="brain-kind">{s.kind}</span> {s.text}
              </li>
            ))}
          </ol>
        )
      ) : null}
    </section>
  )
}
