import { useCallback, useEffect, useRef, useState } from 'react'
import type { LibraryBridge } from '../shared/bridge'
import { errorText } from './workbench'

export interface ModelInfo {
  id: string
  name: string
  is_default: boolean
  efforts: { id: string; label: string; is_default: boolean }[]
}
export interface ProviderInfo {
  harness: 'kiro' | 'grok'
  name: string
  status: { installed: boolean; version: string | null; auth: 'signed_in' | 'signed_out' | 'unknown'; models: ModelInfo[] }
}
export interface FileRef {
  path: string
  inside: boolean
}
export type ToolContent = { type: 'text'; text: string } | { type: 'diff'; file: string | null; old: string | null; new: string | null }
export type Item =
  | { type: 'user'; text: string }
  | { type: 'agent'; text: string }
  | { type: 'thought'; text: string }
  | { type: 'tool'; toolId: string; title: string; kind: string | null; status: string | null; files: FileRef[]; content: ToolContent[]; auto: boolean }
  | { type: 'permission'; requestId: string; title: string; kind: string | null; command: string | null; files: FileRef[]; options: { id: string; name: string; kind: string | null }[]; decided: string | null }
  | { type: 'note'; text: string; tone: 'info' | 'warn' }

export interface Choice {
  harness: 'kiro' | 'grok' | ''
  model: string
  effort: string
}

export interface AgentSession {
  providers: ProviderInfo[] | null
  providersError: string | null
  refreshProviders(): void
  choice: Choice
  setChoice(c: Choice): void
  sessionId: number | null
  items: Item[]
  busy: boolean
  starting: boolean
  error: string | null
  send(text: string): void
  stop(): void
  reset(): void
  decide(requestId: string, optionId: string): void
}

type Update = Record<string, unknown> & { id?: number; kind?: string }

const str = (v: unknown): string | null => (typeof v === 'string' ? v : null)

/** Prefers a signed-in CLI, and its default model. */
function defaultChoice(ps: ProviderInfo[]): Choice {
  const p = ps.find((x) => x.status.auth === 'signed_in' && x.status.models.length > 0) ?? ps.find((x) => x.status.installed)
  if (!p) return { harness: '', model: '', effort: '' }
  const m = p.status.models.find((x) => x.is_default) ?? p.status.models[0]
  return { harness: p.harness, model: m?.id ?? '', effort: '' }
}

/**
 * One coding conversation with a member's CLI. Shared by the agent pane and the Agent view, so switching
 * between them keeps the conversation. `onFilesChanged` hears about files the agent edited in the project.
 */
export function useAgentSession(bridge: LibraryBridge, workspaceRoot: string | null, onFilesChanged: (paths: string[]) => void): AgentSession {
  const [providers, setProviders] = useState<ProviderInfo[] | null>(null)
  const [providersError, setProvidersError] = useState<string | null>(null)
  const [choice, setChoice] = useState<Choice>({ harness: '', model: '', effort: '' })
  const [sessionId, setSessionId] = useState<number | null>(null)
  const [items, setItems] = useState<Item[]>([])
  const [busy, setBusy] = useState(false)
  const [starting, setStarting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const idRef = useRef<number | null>(null)
  const workspaceGeneration = useRef<symbol | null>(null)
  const filesRef = useRef(onFilesChanged)
  useEffect(() => {
    filesRef.current = onFilesChanged
  })

  // A new project means a new conversation: the old session worked in the old folder (the node ends it).
  const [root, setRoot] = useState(workspaceRoot)
  if (root !== workspaceRoot) {
    setRoot(workspaceRoot)
    setItems([])
    setSessionId(null)
    setBusy(false)
    setProviders(null)
  }
  useEffect(() => {
    idRef.current = null
    workspaceGeneration.current = Symbol()
    return () => {
      // A late session id must not send a prompt after the workspace closes or changes.
      workspaceGeneration.current = null
    }
  }, [workspaceRoot])

  const loadProviders = useCallback(
    (refresh: boolean) => {
      bridge.invoke('local.agent.providers', { refresh }).then(
        (r) => {
          const ps = ((r as { providers?: ProviderInfo[] }).providers ?? []).filter((p) => p && p.status)
          setProvidersError(null)
          setProviders(ps)
          setChoice((c) => (c.harness && ps.some((p) => p.harness === c.harness) ? c : defaultChoice(ps)))
        },
        (e: unknown) => setProvidersError(errorText(e)),
      )
    },
    [bridge],
  )

  useEffect(() => {
    if (workspaceRoot) loadProviders(false)
  }, [workspaceRoot, loadProviders])
  useEffect(
    () =>
      bridge.onNodeEvent((name, raw) => {
        const p = (raw ?? {}) as Update
        if (name === 'permission.requested') {
          if (p['agent_id'] !== idRef.current) return
          setItems((xs) => [
            ...xs,
            {
              type: 'permission',
              requestId: String(p['request_id']),
              title: str(p['title']) ?? 'The agent asks for permission',
              kind: str(p['tool_kind']),
              command: str(p['command']),
              files: (p['files'] as FileRef[] | undefined) ?? [],
              options: (p['options'] as { id: string; name: string; kind: string | null }[] | undefined) ?? [],
              decided: null,
            },
          ])
          return
        }
        if (name !== 'agent.update' || p.id !== idRef.current) return
        switch (p.kind) {
          case 'message':
          case 'thought': {
            const type = p.kind === 'message' ? 'agent' : 'thought'
            const text = str(p['text']) ?? ''
            setItems((xs) => {
              const last = xs[xs.length - 1]
              if (last && last.type === type) return [...xs.slice(0, -1), { ...last, text: last.text + text }]
              return [...xs, { type, text }]
            })
            break
          }
          case 'tool':
          case 'auto_allowed': {
            const toolId = String(p['tool_id'] ?? '')
            const files = (p['files'] as FileRef[] | undefined) ?? []
            const content = (p['content'] as ToolContent[] | undefined) ?? []
            setItems((xs) => {
              const i = xs.findIndex((x) => x.type === 'tool' && x.toolId === toolId)
              const prev = i >= 0 ? (xs[i] as Extract<Item, { type: 'tool' }>) : null
              const next: Item = {
                type: 'tool',
                toolId,
                title: str(p['title']) ?? prev?.title ?? 'Tool',
                kind: str(p['tool_kind']) ?? prev?.kind ?? null,
                status: str(p['status']) ?? prev?.status ?? null,
                files: files.length ? files : (prev?.files ?? []),
                content: content.length ? content : (prev?.content ?? []),
                auto: prev?.auto || p.kind === 'auto_allowed',
              }
              if (i < 0) return [...xs, next]
              const copy = xs.slice()
              copy[i] = next
              return copy
            })
            if (p.kind === 'tool' && p['status'] === 'completed') {
              const inside = files.filter((f) => f.inside).map((f) => f.path)
              const diffs = content.flatMap((c) => (c.type === 'diff' && c.file ? [c.file] : []))
              const all = [...new Set([...inside, ...diffs])]
              if (all.length) filesRef.current(all)
            }
            break
          }
          case 'plan':
            break
          case 'turn_end': {
            setBusy(false)
            const reason = str(p['stop_reason'])
            if (reason === 'error') setItems((xs) => [...xs, { type: 'note', tone: 'warn', text: str(p['error']) ?? 'The agent stopped.' }])
            else if (reason === 'cancelled') setItems((xs) => [...xs, { type: 'note', tone: 'info', text: 'Stopped.' }])
            else if (reason && reason !== 'end_turn') setItems((xs) => [...xs, { type: 'note', tone: 'info', text: `The agent ended its turn (${reason}).` }])
            break
          }
          case 'closed':
            setBusy(false)
            setSessionId(null)
            idRef.current = null
            setItems((xs) => [...xs, { type: 'note', tone: 'warn', text: 'The agent session ended. Your next message starts a new one.' }])
            break
        }
      }),
    [bridge],
  )

  const send = useCallback(
    (text: string) => {
      const t = text.trim()
      if (!t || busy || starting) return
      setError(null)
      const go = (id: number) => {
        setItems((xs) => [...xs, { type: 'user', text: t }])
        setBusy(true)
        bridge.invoke('local.agent.prompt', { id, text: t }).catch((e: unknown) => {
          setBusy(false)
          setError(errorText(e))
        })
      }
      if (idRef.current !== null) return go(idRef.current)
      if (!choice.harness) {
        setError('No coding CLI is available. Install and sign in to Kiro or Grok.')
        return
      }
      setStarting(true)
      const generation = workspaceGeneration.current
      bridge
        .invoke('local.agent.start', { harness: choice.harness, model: choice.model || undefined, effort: choice.effort || undefined })
        .then(
          (r) => {
            if (!generation || generation !== workspaceGeneration.current) return
            const id = (r as { id: number }).id
            idRef.current = id
            setSessionId(id)
            go(id)
          },
          (e: unknown) => setError(errorText(e)),
        )
        .finally(() => setStarting(false))
    },
    [bridge, busy, starting, choice],
  )

  const stop = useCallback(() => {
    if (idRef.current !== null) bridge.invoke('local.agent.cancel', { id: idRef.current }).catch(() => undefined)
  }, [bridge])

  const reset = useCallback(() => {
    const id = idRef.current
    idRef.current = null
    setSessionId(null)
    setItems([])
    setBusy(false)
    setError(null)
    if (id !== null) bridge.invoke('local.agent.close', { id }).catch(() => undefined)
  }, [bridge])

  const decide = useCallback(
    (requestId: string, optionId: string) => {
      const id = idRef.current
      if (id === null) return
      setItems((xs) => xs.map((x) => (x.type === 'permission' && x.requestId === requestId ? { ...x, decided: optionId } : x)))
      bridge.invoke('local.permissions.decide', { agent_id: id, request_id: requestId, option_id: optionId }).catch((e: unknown) => setError(errorText(e)))
    },
    [bridge],
  )

  const choose = useCallback((c: Choice) => {
    setChoice(c)
    // Another CLI or model takes effect in a new session.
    if (idRef.current !== null) {
      const id = idRef.current
      idRef.current = null
      setSessionId(null)
      setItems((xs) => (xs.length ? [...xs, { type: 'note', tone: 'info', text: 'Model changed. Your next message starts a new session.' }] : xs))
      bridge.invoke('local.agent.close', { id }).catch(() => undefined)
    }
  }, [bridge])

  return {
    providers,
    providersError,
    refreshProviders: () => {
      setProvidersError(null)
      loadProviders(true)
    },
    choice,
    setChoice: choose,
    sessionId,
    items,
    busy,
    starting,
    error,
    send,
    stop,
    reset,
    decide,
  }
}
