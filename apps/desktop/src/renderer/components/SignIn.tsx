import { useState } from 'react'
import { Mark } from '../icons/Icon'
import type { NodeView } from '../node-session'

const PROVIDERS = ['Google', 'Microsoft', 'GitHub'] as const

export function SignIn({ node }: { node: NodeView }) {
  const unavailable = node.phase === 'unavailable'
  const [email, setEmail] = useState('')
  const [name, setName] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      await window.library.invoke('session.dev_sign_in', { email: email.trim(), name: name.trim() || email.trim() })
    } catch (err) {
      setError(err instanceof Error ? err.message.replace(/^Error invoking remote method '[^']+': /, '') : 'Sign-in failed.')
    } finally {
      setBusy(false)
    }
  }
  return (
    <main className="signin">
      <div className="signin-card pane">
        <span className="signin-mark">
          <Mark size={48} />
        </span>
        <h1 className="text-display signin-title">Sign in to Library</h1>
        <p className="signin-lead">Use the account your company set up.</p>
        <div className="signin-actions">
          {PROVIDERS.map((p) => (
            <button key={p} type="button" className="btn" disabled>
              Continue with {p}
            </button>
          ))}
        </div>
        {unavailable ? (
          <p className="signin-note signin-error" role="alert">
            The local node did not start, so signing in is not possible. Restart Library. If this keeps happening, reinstall the app.
          </p>
        ) : (
          <form className="signin-dev" onSubmit={submit} aria-label="Development sign-in">
            <p className="signin-note">Company sign-in is not connected yet. Sign in to the demo company with any email.</p>
            <label className="field">
              <span>Email</span>
              <input type="email" required autoComplete="email" value={email} onChange={(e) => setEmail(e.target.value)} />
            </label>
            <label className="field">
              <span>Name</span>
              <input type="text" autoComplete="name" value={name} onChange={(e) => setName(e.target.value)} />
            </label>
            <button type="submit" className="btn btn-primary" disabled={busy || !email.includes('@')}>
              {busy ? 'Signing in' : 'Sign in to the demo company'}
            </button>
            {error ? (
              <p className="signin-note signin-error" role="alert">
                {error}
              </p>
            ) : null}
          </form>
        )}
      </div>
    </main>
  )
}
