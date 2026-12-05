import { useEffect, useRef, useState, type ReactNode } from 'react'
import type { AgentSession, Item, ProviderInfo, ToolContent } from '../agent-session'
import { Icon } from '../icons/Icon'
import { EmptyState } from './EmptyState'

/** Agent text with fenced code blocks set apart; everything else stays plain text. */
function Rich({ text }: { text: string }) {
  const parts = text.split(/```[^\n]*\n?/)
  return (
    <>
      {parts.map((p, i) =>
        i % 2 === 1 ? (
          <pre key={i} className="agent-code">
            {p.replace(/\n$/, '')}
          </pre>
        ) : p.trim() ? (
          <p key={i} className="agent-text">
            {p.trim()}
          </p>
        ) : null,
      )}
    </>
  )
}

function Diff({ c }: { c: Extract<ToolContent, { type: 'diff' }> }) {
  const old = c.old ? c.old.split('\n') : []
  const now = (c.new ?? '').split('\n')
  const removed = old.filter((l) => !now.includes(l))
  const added = now.filter((l) => !old.includes(l))
  return (
    <div className="agent-diff">
      <div className="agent-diff-file">{c.file ?? 'a file outside the project'}</div>
      <pre className="agent-code">
        {removed.slice(0, 40).map((l, i) => (
          <span key={'r' + i} className="diff-del">
            - {l}
            {'\n'}
          </span>
        ))}
        {added.slice(0, 80).map((l, i) => (
          <span key={'a' + i} className="diff-add">
            + {l}
            {'\n'}
          </span>
        ))}
        {removed.length > 40 || added.length > 80 ? <span className="diff-more">…</span> : null}
      </pre>
    </div>
  )
}

const STATUS: Record<string, string> = { pending: 'Waiting', in_progress: 'Running', completed: 'Done', failed: 'Failed' }

function ToolCard({ item }: { item: Extract<Item, { type: 'tool' }> }) {
  const [open, setOpen] = useState(false)
  const texts = item.content.filter((c) => c.type === 'text')
  const diffs = item.content.filter((c): c is Extract<ToolContent, { type: 'diff' }> => c.type === 'diff')
  return (
    <div className={`agent-tool agent-tool-${item.status ?? 'pending'}`}>
      <button type="button" className="agent-tool-head" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        <Icon name={open ? 'chevronDown' : 'chevronRight'} size={14} />
        <span className="agent-tool-title">{item.title}</span>
        <span className="agent-tool-status">
          {STATUS[item.status ?? ''] ?? ''}
          {item.auto ? ' · allowed (inside the project)' : ''}
        </span>
      </button>
      {item.files.length ? (
        <div className="agent-files">
          {item.files.map((f) => (
            <span key={f.path} className={`agent-file${f.inside ? '' : ' agent-file-outside'}`}>
              {f.path}
            </span>
          ))}
        </div>
      ) : null}
      {diffs.map((d, i) => (
        <Diff key={i} c={d} />
      ))}
      {open && texts.length ? (
        <pre className="agent-code">{texts.map((t) => (t.type === 'text' ? t.text : '')).join('\n')}</pre>
      ) : null}
    </div>
  )
}

function PermissionCard({ item, onDecide }: { item: Extract<Item, { type: 'permission' }>; onDecide(id: string): void }) {
  const chosen = item.options.find((o) => o.id === item.decided)
  return (
    <div className="agent-permission" role="group" aria-label="Permission request">
      <div className="agent-permission-title">
        <Icon name="lock" size={14} /> {item.title}
      </div>
      {item.command ? <pre className="agent-code">{item.command}</pre> : null}
      {item.files.length ? (
        <div className="agent-files">
          {item.files.map((f) => (
            <span key={f.path} className={`agent-file${f.inside ? '' : ' agent-file-outside'}`}>
              {f.path}
              {f.inside ? '' : ' (outside the project)'}
            </span>
          ))}
        </div>
      ) : null}
      {chosen ? (
        <div className="agent-permission-done">You chose: {chosen.name}</div>
      ) : (
        <div className="agent-permission-actions">
          {item.options.map((o) => (
            <button key={o.id} type="button" className={`btn${o.kind === 'allow_once' ? ' btn-primary' : ''}`} onClick={() => onDecide(o.id)}>
              {o.name}
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

function Picker({ agent }: { agent: AgentSession }) {
  const ps = agent.providers ?? []
  const p: ProviderInfo | undefined = ps.find((x) => x.harness === agent.choice.harness)
  const model = p?.status.models.find((m) => m.id === agent.choice.model)
  const label = (x: ProviderInfo) =>
    !x.status.installed ? `${x.name} (not installed)` : x.status.auth === 'signed_out' ? `${x.name} (signed out)` : x.status.models.length === 0 ? `${x.name} (no models)` : x.name
  return (
    <div className="agent-picker">
      <select
        aria-label="Coding CLI"
        value={agent.choice.harness}
        onChange={(e) => {
          const np = ps.find((x) => x.harness === e.target.value)
          const m = np?.status.models.find((x) => x.is_default) ?? np?.status.models[0]
          agent.setChoice({ harness: (e.target.value as 'kiro' | 'grok') || '', model: m?.id ?? '', effort: '' })
        }}
      >
        {ps.length === 0 ? <option value="">No coding CLI found</option> : null}
        {ps.map((x) => (
          <option key={x.harness} value={x.harness} disabled={!x.status.installed || x.status.auth === 'signed_out'}>
            {label(x)}
          </option>
        ))}
      </select>
      <select aria-label="Model" value={agent.choice.model} onChange={(e) => agent.setChoice({ ...agent.choice, model: e.target.value, effort: '' })} disabled={!p || p.status.models.length === 0}>
        {(p?.status.models ?? []).map((m) => (
          <option key={m.id} value={m.id}>
            {m.name}
          </option>
        ))}
      </select>
      {model && model.efforts.length ? (
        <select aria-label="Reasoning" value={agent.choice.effort} onChange={(e) => agent.setChoice({ ...agent.choice, effort: e.target.value })}>
          <option value="">Default reasoning</option>
          {model.efforts.map((x) => (
            <option key={x.id} value={x.id}>
              {x.label || x.id}
            </option>
          ))}
        </select>
      ) : null}
      <button type="button" className="icon-btn" aria-label="Look for coding CLIs again" title="Refresh" onClick={agent.refreshProviders}>
        <Icon name="refresh" size={16} />
      </button>
    </div>
  )
}

/** The coding agent: pick a CLI and model, talk to it, and answer what it asks permission for. */
export function AgentPanel({ agent, hasWorkspace, onNew }: { agent: AgentSession; hasWorkspace: boolean; onNew?: () => void }) {
  const [text, setText] = useState('')
  const end = useRef<HTMLDivElement>(null)
  useEffect(() => {
    end.current?.scrollIntoView?.({ block: 'end' })
  }, [agent.items])

  if (!hasWorkspace) return <EmptyState title="No project open">Open a folder, then ask a coding agent to work in it.</EmptyState>

  const body: ReactNode[] = agent.items.map((it, i) => {
    switch (it.type) {
      case 'user':
        return (
          <div key={i} className="agent-msg agent-user">
            {it.text}
          </div>
        )
      case 'agent':
        return (
          <div key={i} className="agent-msg agent-reply">
            <Rich text={it.text} />
          </div>
        )
      case 'thought':
        return (
          <details key={i} className="agent-thought">
            <summary>Thinking</summary>
            {it.text}
          </details>
        )
      case 'tool':
        return <ToolCard key={i} item={it} />
      case 'permission':
        return <PermissionCard key={i} item={it} onDecide={(o) => agent.decide(it.requestId, o)} />
      case 'note':
        return (
          <div key={i} className={`agent-note agent-note-${it.tone}`}>
            {it.text}
          </div>
        )
    }
  })

  const submit = () => {
    if (!text.trim()) return
    agent.send(text)
    setText('')
  }
  const loading = agent.providers === null && !agent.providersError

  return (
    <div className="agent-panel">
      <div className="agent-top">
        {loading ? <span className="agent-hint">Looking for coding CLIs on this computer…</span> : <Picker agent={agent} />}
        <button
          type="button"
          className="icon-btn"
          aria-label="New conversation"
          title="New conversation"
          onClick={() => {
            agent.reset()
            onNew?.()
          }}
        >
          <Icon name="plus" size={16} />
        </button>
      </div>
      {agent.providersError ? (
        <p className="brain-error" role="alert">
          {agent.providersError}
        </p>
      ) : null}
      <div className="agent-log" aria-live="polite" aria-label="Conversation">
        {agent.items.length === 0 ? (
          <EmptyState title="Ask the agent">It reads and edits files in this project. Shell commands and anything outside the project wait for your OK.</EmptyState>
        ) : (
          body
        )}
        {agent.starting ? <div className="agent-note agent-note-info">Starting the agent…</div> : null}
        {agent.busy ? <div className="agent-note agent-note-info">Working…</div> : null}
        <div ref={end} />
      </div>
      {agent.error ? (
        <p className="brain-error agent-error" role="alert">
          {agent.error}
        </p>
      ) : null}
      <form
        className="agent-input"
        onSubmit={(e) => {
          e.preventDefault()
          submit()
        }}
      >
        <textarea
          aria-label="Message the agent"
          placeholder="Describe a change, ask about the code…"
          value={text}
          rows={3}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !e.shiftKey) {
              e.preventDefault()
              submit()
            }
          }}
        />
        {agent.busy ? (
          <button type="button" className="btn" onClick={agent.stop} aria-label="Stop the agent">
            <Icon name="stop" size={14} /> Stop
          </button>
        ) : (
          <button type="submit" className="btn btn-primary" disabled={!text.trim() || agent.starting} aria-label="Send">
            <Icon name="send" size={14} /> Send
          </button>
        )}
      </form>
    </div>
  )
}
