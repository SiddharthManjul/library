import { APP_METHODS, PROGRAMMING_EVENTS, PROGRAMMING_METHODS, type AppMethod } from '../generated/app-methods'

/** Methods only the main process calls: opening a project follows the member's own folder choice. */
export const MAIN_ONLY: ReadonlySet<AppMethod> = new Set<AppMethod>(['local.workspace.open'])
const allowed: ReadonlySet<string> = new Set(APP_METHODS.filter((m) => !MAIN_ONLY.has(m)))
const programmingMethods: ReadonlySet<string> = new Set(PROGRAMMING_METHODS)
const programmingEvents: ReadonlySet<string> = new Set(PROGRAMMING_EVENTS)
const MAX_PARAMS_BYTES = 256 * 1024
/** Saving a file carries the whole file (the node takes up to 2 MiB of text). */
const LARGE_PARAMS: Readonly<Record<string, number>> = { 'local.fs.write': 5 * 1024 * 1024 }

export type Checked = { ok: true; method: string; params: Record<string, unknown> } | { ok: false; reason: string }

/** Everything the renderer sends to the node passes this check, in both the preload and the main process. */
export function checkInvoke(method: unknown, params: unknown, programming = false): Checked {
  if (typeof method !== 'string' || !allowed.has(method)) return { ok: false, reason: 'unknown method' }
  if (!programming && programmingMethods.has(method)) return { ok: false, reason: 'programming workspace disabled' }
  const p = params ?? {}
  if (typeof p !== 'object' || Array.isArray(p) || Object.getPrototypeOf(p) !== Object.prototype) {
    return { ok: false, reason: 'params must be a plain object' }
  }
  let text: string
  try {
    text = JSON.stringify(p)
  } catch {
    return { ok: false, reason: 'params must be JSON' }
  }
  if (text.length > (LARGE_PARAMS[method] ?? MAX_PARAMS_BYTES)) return { ok: false, reason: 'params too large' }
  return { ok: true, method, params: p as Record<string, unknown> }
}

export const WINDOW_ACTIONS = ['minimize', 'maximize', 'close'] as const
export type WindowAction = (typeof WINDOW_ACTIONS)[number]

export function isWindowAction(a: unknown): a is WindowAction {
  return typeof a === 'string' && (WINDOW_ACTIONS as readonly string[]).includes(a)
}

/** Node notifications the renderer may receive. Everything else the node sends stays in the main process. */
export const NODE_EVENTS = ['agent.update', 'permission.requested', 'terminal.output', 'terminal.exited'] as const
export type NodeEvent = (typeof NODE_EVENTS)[number]
export function isNodeEvent(e: unknown, programming = false): e is NodeEvent {
  return typeof e === 'string' && (NODE_EVENTS as readonly string[]).includes(e) && (programming || !programmingEvents.has(e))
}

export const WORKSPACE_ACTIONS = ['pick', 'restore'] as const
export type WorkspaceAction = (typeof WORKSPACE_ACTIONS)[number]
export function isWorkspaceAction(a: unknown): a is WorkspaceAction {
  return typeof a === 'string' && (WORKSPACE_ACTIONS as readonly string[]).includes(a)
}

export interface WorkspaceInfo {
  root: string
  name: string
}

export interface LibraryBridge {
  invoke(method: string, params?: Record<string, unknown>): Promise<unknown>
  onNodeStatus(cb: (status: string) => void): () => void
  /** Notifications from the node: agent turns, permission requests and terminal output. */
  onNodeEvent(cb: (name: NodeEvent, params: unknown) => void): () => void
  /** `pick` asks the member for a folder and opens it; `restore` reopens the last one. Null when none. */
  workspace(action: WorkspaceAction): Promise<WorkspaceInfo | null>
  /** Minimise, maximise or close the window. Only used where the app draws its own window buttons (Linux). */
  windowControl(action: WindowAction): Promise<void>
  platform: string
  /** Development only: show the shell without signing in. */
  previewShell: boolean
}
