import { EventEmitter } from 'node:events'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, it, vi } from 'vitest'
import { PROGRAMMING_EVENTS, PROGRAMMING_METHODS } from '../../src/generated/app-methods'

// Exercise the registered main-process handlers directly, bypassing preload and the UI.
const folders: string[] = []
afterEach(() => {
  vi.unstubAllEnvs()
  vi.doUnmock('electron')
  vi.doUnmock('../../src/main/node-client')
  vi.resetModules()
  for (const dir of folders.splice(0)) rmSync(dir, { recursive: true, force: true })
})

async function launch({ packaged = false, preview = false, optIn = true, supported = true } = {}) {
  const dir = mkdtempSync(join(tmpdir(), 'library-ipc-'))
  folders.push(dir)
  vi.stubEnv('LIBRARY_ENABLE_PROGRAMMING_WORKSPACE', optIn ? '1' : undefined)
  vi.stubEnv('LIBRARY_PREVIEW_SHELL', preview ? '1' : undefined)
  vi.stubEnv('LIBRARY_DEV_WORKSPACE', undefined)
  const contents = { mainFrame: {}, send: vi.fn() }
  const sender = { sender: contents, senderFrame: contents.mainFrame }
  type Handler = (event: unknown, ...args: unknown[]) => Promise<unknown>
  const handlers = new Map<string, Handler>()
  const pick = vi.fn(async () => ({ canceled: false, filePaths: [dir] }))
  const node = Object.assign(new EventEmitter(), {
    programmingSession: supported ? Symbol() : null,
    start: vi.fn(),
    request: vi.fn(async (method: string): Promise<unknown> => {
      if (method === 'node.info') return { programming_workspace: supported }
      if (method === 'session.state') return { state: 'signed_in' }
      if (method === 'local.workspace.open') return { root: dir, name: 'project' }
      return {}
    }),
  })
  vi.doMock('../../src/main/node-client', () => ({
    NodeClient: class { constructor() { return node } },
    RpcFailure: Error,
  }))
  vi.doMock('electron', () => ({
    app: { isPackaged: packaged, requestSingleInstanceLock: () => true, on: vi.fn(), whenReady: () => Promise.resolve(), getPath: () => dir, getAppPath: () => dir },
    BrowserWindow: class extends EventEmitter {
      webContents = contents
      loadURL = vi.fn()
    },
    dialog: { showOpenDialog: pick },
    ipcMain: { handle: (name: string, handler: Handler) => handlers.set(name, handler) },
    session: { defaultSession: {
      webRequest: { onHeadersReceived: vi.fn() },
      setPermissionRequestHandler: vi.fn(), setPermissionCheckHandler: vi.fn(),
    } },
    shell: {},
  }))
  await import('../../src/main/index')
  const invoke = (method: string) => handlers.get('library:invoke')!(sender, method, {})
  const workspace = (action: string) => handlers.get('library:workspace')!(sender, action)
  return { dir, saved: join(dir, 'workspace.json'), node, contents, pick, invoke, workspace }
}

it.each([{ packaged: true }, { preview: true }, { optIn: false }, { supported: false }])('blocks all programming IPC for %o', async options => {
  const { dir, saved, node, contents, pick, invoke, workspace } = await launch(options)
  const previous = JSON.stringify({ root: dir })
  writeFileSync(saved, previous)
  vi.stubEnv('LIBRARY_DEV_WORKSPACE', dir)
  for (const method of PROGRAMMING_METHODS) await expect(invoke(method)).rejects.toThrow('Blocked')
  for (const action of ['pick', 'restore']) await expect(workspace(action)).rejects.toThrow('disabled')
  for (const name of PROGRAMMING_EVENTS) node.emit('notification', name, {})
  expect(contents.send).not.toHaveBeenCalled()
  expect(pick).not.toHaveBeenCalled()
  expect(node.request).not.toHaveBeenCalled()
  expect(readFileSync(saved, 'utf8')).toBe(previous)
  await expect(invoke('node.info')).resolves.toMatchObject({ programming_workspace: false })
  for (const method of ['local.context', 'local.ask', 'local.sync_status', 'session.sign_out']) {
    await expect(invoke(method)).resolves.toEqual({})
  }
})

it('allows an opted-in workspace, keeping folder opening exclusive to the main process', async () => {
  const { dir, node, contents, invoke, workspace } = await launch()
  await expect(invoke('node.info')).resolves.toMatchObject({ programming_workspace: true })
  await expect(invoke('local.workspace.open')).rejects.toThrow('Blocked')
  await expect(workspace('pick')).resolves.toMatchObject({ root: dir })
  await expect(workspace('restore')).resolves.toMatchObject({ root: dir })
  await expect(invoke('local.fs.list')).resolves.toEqual({})
  node.emit('notification', 'terminal.output', {})
  expect(contents.send).toHaveBeenCalledWith('library:node-event', 'terminal.output', {})
})

it('never asks a signed-out member for a folder', async () => {
  const { node, pick, workspace } = await launch()
  node.request.mockResolvedValueOnce({ state: 'signed_out' })
  await expect(workspace('pick')).resolves.toBeNull()
  expect(pick).not.toHaveBeenCalled()
})

it.each(['restart', 'sign-out'])('discards a picker reply after %s', async change => {
  const { dir, saved, node, pick, invoke, workspace } = await launch()
  pick.mockImplementationOnce(async () => {
    if (change === 'restart') node.programmingSession = Symbol()
    else await invoke('session.sign_out')
    return { canceled: false, filePaths: [dir] }
  })
  await expect(workspace('pick')).resolves.toBeNull()
  expect(node.request.mock.calls.map(([method]) => method)).not.toContain('local.workspace.open')
  expect(existsSync(saved)).toBe(false)
})

it('does not remember a folder from a previous node', async () => {
  const { dir, saved, node, workspace } = await launch()
  node.request.mockResolvedValueOnce({ state: 'signed_in' }).mockImplementationOnce(async () => {
    node.programmingSession = Symbol()
    return { root: dir, name: 'project' }
  })
  await expect(workspace('pick')).resolves.toBeNull()
  expect(existsSync(saved)).toBe(false)
})
