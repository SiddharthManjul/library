import { describe, expect, it } from 'vitest'
import { APP_METHODS, PROGRAMMING_EVENTS, PROGRAMMING_METHODS, REMOTE_METHODS } from '../../src/generated/app-methods'
import { MAIN_ONLY, NODE_EVENTS, WINDOW_ACTIONS, WORKSPACE_ACTIONS, checkInvoke, isNodeEvent, isWindowAction, isWorkspaceAction } from '../../src/shared/bridge'

describe('bridge allowlist', () => {
  it('allows every app-to-node method and nothing else', () => {
    for (const m of APP_METHODS) {
      expect(checkInvoke(m, {}, true).ok, m).toBe(!MAIN_ONLY.has(m))
      expect(checkInvoke(m, {}).ok, m).toBe(!MAIN_ONLY.has(m) && !PROGRAMMING_METHODS.some(p => p === m))
    }
    for (const m of REMOTE_METHODS) expect(checkInvoke(m, {}).ok, m).toBe(false)
    for (const m of ['', 'fs.readFile', 'shell.exec', '__proto__', 'node.info ', 'NODE.INFO']) expect(checkInvoke(m, {}).ok, m).toBe(false)
    expect(APP_METHODS).toContain('node.info')
    expect(APP_METHODS).not.toContain('sync.subscribe')
  })
  it('leaves opening a project to the main process, which asks the member for the folder', () => {
    expect(APP_METHODS).toContain('local.workspace.open')
    expect(checkInvoke('local.workspace.open', { path: '/' }, true).ok).toBe(false)
    expect(checkInvoke('local.workspace.current', {}, true).ok).toBe(true)
  })

  it('rejects non-string methods', () => {
    for (const m of [null, undefined, 42, {}, ['node.info'], Symbol.for('x')]) expect(checkInvoke(m, {}).ok).toBe(false)
  })

  it('accepts plain objects only as params', () => {
    expect(checkInvoke('node.info', undefined).ok).toBe(true)
    expect(checkInvoke('node.info', { a: 1 }).ok).toBe(true)
    for (const p of [[], 'x', 5, new Date(), new Map(), Object.create({ inherited: 1 })]) expect(checkInvoke('node.info', p).ok).toBe(false)
  })

  it('rejects params that are circular or too large', () => {
    const circular: Record<string, unknown> = {}
    circular['self'] = circular
    expect(checkInvoke('node.info', circular).ok).toBe(false)
    expect(checkInvoke('node.info', { blob: 'x'.repeat(300_000) }).ok).toBe(false)
  })
  it('lets a saved file be larger, within its own limit', () => {
    expect(checkInvoke('local.fs.write', { path: 'a.rs', text: 'x'.repeat(2_000_000) }, true).ok).toBe(true)
    expect(checkInvoke('local.fs.write', { path: 'a.rs', text: 'x'.repeat(6_000_000) }, true).ok).toBe(false)
    expect(checkInvoke('local.terminal.input', { id: 1, data: 'x'.repeat(300_000) }, true).ok).toBe(false)
  })
})

describe('node events and workspace actions', () => {
  it('pass on only the notifications the renderer handles', () => {
    for (const e of NODE_EVENTS) {
      expect(isNodeEvent(e, true)).toBe(true)
      expect(isNodeEvent(e)).toBe(!PROGRAMMING_EVENTS.some(p => p === e))
    }
    for (const e of ['sync.delta', 'relay.offer', 'scope.revoked', '', null, 1]) expect(isNodeEvent(e)).toBe(false)
  })
  it('allow exactly pick and restore', () => {
    for (const a of WORKSPACE_ACTIONS) expect(isWorkspaceAction(a)).toBe(true)
    for (const a of ['open', '/etc', '', null, {}]) expect(isWorkspaceAction(a)).toBe(false)
  })
})
describe('window actions', () => {
  it('allows exactly minimise, maximise and close', () => {
    for (const a of WINDOW_ACTIONS) expect(isWindowAction(a)).toBe(true)
    for (const a of ['quit', 'reload', 'devtools', '', null, 1, {}]) expect(isWindowAction(a)).toBe(false)
  })
})
