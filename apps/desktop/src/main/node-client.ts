import { EventEmitter } from 'node:events'
import type { RpcResponse } from '../generated/protocol/RpcResponse'

/** The slice of a child process the client needs, so tests can supply a fake. */
export interface ChildLike {
  stdin: { write(chunk: string): boolean; end(): void }
  stdout: { on(event: 'data', cb: (chunk: Buffer | string) => void): unknown }
  stderr: { on(event: 'data', cb: (chunk: Buffer | string) => void): unknown } | null
  on(event: 'exit' | 'error', cb: (...args: unknown[]) => void): unknown
  kill(): boolean
}

export type NodeStatus = 'starting' | 'ready' | 'restarting' | 'failed' | 'stopped'

export class RpcFailure extends Error {
  constructor(
    public readonly code: number,
    message: string,
    public readonly data: unknown = null,
  ) {
    super(message)
    this.name = 'RpcFailure'
  }
}

export interface NodeClientOptions {
  timeoutMs?: number
  /** A node line longer than this is a protocol violation and the node is restarted. */
  maxLineBytes?: number
  maxRestarts?: number
  restartWindowMs?: number
  backoffMs?: number
}

interface Pending {
  resolve: (v: unknown) => void
  reject: (e: Error) => void
  timer: ReturnType<typeof setTimeout>
}

/**
 * Speaks line-delimited JSON-RPC to the local node over stdio. Restarts the node when it exits
 * (with backoff, and a cap so a crash loop ends in `failed`). Requests never outlive their timeout.
 * Params and results are never logged.
 */
export class NodeClient extends EventEmitter {
  private child: ChildLike | null = null
  private workspace: symbol | null = null
  private nextId = 1
  private pending = new Map<number, Pending>()
  private buffer = ''
  private restarts: number[] = []
  private stopped = false
  private status: NodeStatus = 'stopped'
  private readonly opt: Required<NodeClientOptions>

  constructor(
    private readonly spawn: () => ChildLike,
    options: NodeClientOptions = {},
  ) {
    super()
    this.opt = { timeoutMs: 10_000, maxLineBytes: 8 * 1024 * 1024, maxRestarts: 5, restartWindowMs: 60_000, backoffMs: 250, ...options }
  }

  getStatus(): NodeStatus {
    return this.status
  }

  /** Each opt-in node gets a distinct token so a folder picker cannot outlive its node. */
  get programmingSession(): symbol | null {
    return this.status === 'ready' ? this.workspace : null
  }

  start(): void {
    this.stopped = false
    this.launch('starting')
  }

  stop(): void {
    this.stopped = true
    this.setStatus('stopped')
    this.failAll(new Error('The local node stopped.'))
    try {
      this.child?.stdin.end()
      this.child?.kill()
    } catch {
      // The process may already be gone.
    }
    this.child = null
  }

  /** `timeoutMs` overrides the default for calls that wait on a model, such as `local.ask`. */
  request(method: string, params: unknown = {}, timeoutMs?: number): Promise<unknown> {
    const child = this.child
    if (!child || this.status === 'failed' || this.status === 'stopped') {
      return Promise.reject(new Error('The local node is not running.'))
    }
    const id = this.nextId++
    const response = new Promise<unknown>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id)
        reject(new Error('The local node did not answer in time.'))
      }, timeoutMs ?? this.opt.timeoutMs)
      this.pending.set(id, { resolve, reject, timer })
      try {
        child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n')
      } catch {
        clearTimeout(timer)
        this.pending.delete(id)
        reject(new Error('The local node is not reachable.'))
      }
    })
    if (method !== 'node.info') return response
    // Only the startup handshake grants access. A failed or incompatible poll revokes it.
    return response.then(
      info => {
        if (child === this.child && !supportsProgramming(info)) this.workspace = null
        return info
      },
      error => {
        if (child === this.child) this.workspace = null
        throw error
      },
    )
  }

  private launch(status: NodeStatus): void {
    this.buffer = ''
    // The token stays inaccessible until the handshake succeeds. Any missing or
    // invalid capability clears it for this child's lifetime, even during startup.
    this.workspace = Symbol()
    this.setStatus(status)
    let child: ChildLike
    try {
      child = this.spawn()
    } catch {
      this.onExit()
      return
    }
    this.child = child
    child.stdout.on('data', (chunk) => this.onData(child, chunk.toString()))
    // stderr carries diagnostics only; it is drained so the pipe never fills, and never forwarded.
    child.stderr?.on('data', () => undefined)
    child.on('error', () => this.onExit(child))
    child.on('exit', () => this.onExit(child))
    // The node answers `node.info` as soon as it is up, which is how we know it is ready.
    this.request('node.info').then(
      () => child === this.child && this.setStatus('ready'),
      () => undefined,
    )
  }

  private onData(child: ChildLike, text: string): void {
    if (child !== this.child) return
    this.buffer += text
    let nl = this.buffer.indexOf('\n')
    while (nl >= 0) {
      const line = this.buffer.slice(0, nl)
      this.buffer = this.buffer.slice(nl + 1)
      this.onLine(line)
      nl = this.buffer.indexOf('\n')
    }
    if (Buffer.byteLength(this.buffer) > this.opt.maxLineBytes) {
      this.buffer = ''
      try {
        child.kill()
      } catch {
        // Already gone.
      }
    }
  }

  private onLine(line: string): void {
    let msg: RpcResponse & { method?: unknown; params?: unknown }
    try {
      msg = JSON.parse(line) as RpcResponse & { method?: unknown; params?: unknown }
    } catch {
      return
    }
    // A notification: no id, a method name. The main process decides which ones reach the renderer.
    if (typeof msg.method === 'string' && (msg as { id?: unknown }).id === undefined) {
      this.emit('notification', msg.method, msg.params)
      return
    }
    const p = typeof msg.id === 'number' ? this.pending.get(msg.id) : undefined
    if (!p) return
    this.pending.delete(msg.id)
    clearTimeout(p.timer)
    if (msg.error) p.reject(new RpcFailure(msg.error.code, msg.error.message, msg.error.data))
    else p.resolve(msg.result)
  }

  private onExit(child?: ChildLike): void {
    if (child && child !== this.child) return
    this.child = null
    this.failAll(new Error('The local node stopped unexpectedly.'))
    if (this.stopped) return
    const now = Date.now()
    this.restarts = this.restarts.filter((t) => now - t < this.opt.restartWindowMs)
    if (this.restarts.length >= this.opt.maxRestarts) {
      this.setStatus('failed')
      return
    }
    const delay = this.opt.backoffMs * 2 ** this.restarts.length
    this.restarts.push(now)
    this.setStatus('restarting')
    setTimeout(() => !this.stopped && this.launch('restarting'), delay)
  }

  private failAll(err: Error): void {
    for (const [id, p] of this.pending) {
      clearTimeout(p.timer)
      p.reject(err)
      this.pending.delete(id)
    }
  }

  private setStatus(s: NodeStatus): void {
    if (this.status === s) return
    this.status = s
    this.emit('status', s)
  }
}

function supportsProgramming(info: unknown): boolean {
  return typeof info === 'object' && info !== null && 'programming_workspace' in info && info.programming_workspace === true
}
