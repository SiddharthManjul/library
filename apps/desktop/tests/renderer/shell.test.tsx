// @vitest-environment jsdom
import { act, fireEvent, render, screen, within } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { App } from '../../src/renderer/App'
import type { LibraryBridge } from '../../src/shared/bridge'

const info = { name: 'library-node', version: '0.0.1', protocol: 1, platform: 'linux-x86_64' }

function bridge(over: Partial<LibraryBridge> & { session?: unknown; fail?: boolean; capability?: unknown } = {}): LibraryBridge {
  const { session = { state: 'signed_out' }, fail = false, capability, ...rest } = over
  return {
    invoke: vi.fn(async (m: string) => {
      if (fail) throw new Error('down')
      if (m === 'node.info') return capability === undefined ? info : { ...info, programming_workspace: capability }
      if (m === 'session.state') return session
      throw new Error('unexpected ' + m)
    }),
    onNodeStatus: () => () => undefined,
    onNodeEvent: () => () => undefined,
    workspace: vi.fn(async () => null),
    platform: 'linux',
    previewShell: false,
    windowControl: vi.fn(async () => undefined),
    ...rest,
  }
}
const mount = (b: LibraryBridge) => {
  window.library = b
  return render(<App />)
}

describe('sign-in screen', () => {
  it('shows when no member is signed in, with the node status in words', async () => {
    mount(bridge())
    expect(await screen.findByRole('heading', { name: 'Sign in to Library' })).toBeTruthy()
    expect(await screen.findByText(/Local node ready · v0\.0\.1/)).toBeTruthy()
    for (const p of ['Google', 'Microsoft', 'GitHub']) expect((screen.getByRole('button', { name: `Continue with ${p}` }) as HTMLButtonElement).disabled).toBe(true)
  })

  it('says plainly when the node did not start', async () => {
    mount(bridge({ fail: true }))
    expect((await screen.findByRole('alert')).textContent).toMatch(/local node did not start/i)
    expect(screen.getByText('Local node unavailable')).toBeTruthy()
  })

  it('does not show the shell controls before sign-in', async () => {
    mount(bridge())
    await screen.findByRole('heading', { name: 'Sign in to Library' })
    expect(screen.queryByRole('navigation', { name: 'Activity bar' })).toBeNull()
    expect(screen.queryByRole('button', { name: 'Toggle sidebar' })).toBeNull()
  })
})

describe('shell', () => {
  const signedIn = { state: 'signed_in', tenant_id: 't', user_id: 'u', link: 'online' }

  it('replaces sign-in once the node reports a member', async () => {
    mount(bridge({ session: signedIn }))
    expect(await screen.findByRole('navigation', { name: 'Activity bar' })).toBeTruthy()
    expect(screen.queryByRole('heading', { name: 'Sign in to Library' })).toBeNull()
  })

  it.each([false, undefined, 'true', 1])('opens Brain without starting programming when the capability is %s', async (capability) => {
    const b = bridge({ session: signedIn, capability, onNodeEvent: vi.fn(() => () => undefined) })
    mount(b)
    await screen.findByRole('searchbox', { name: 'Search or ask' })
    expect(screen.getByRole('button', { name: 'Sign out' })).toBeTruthy()
    expect(b.workspace).not.toHaveBeenCalled()
    expect(b.onNodeEvent).not.toHaveBeenCalled()
    expect(vi.mocked(b.invoke).mock.calls.every(([m]) => ['node.info', 'session.state', 'local.sync_status'].includes(m))).toBe(true)
  })

  it('keeps shared navigation and the panel available without exposing coding controls', async () => {
    const b = bridge({ session: signedIn, capability: false })
    mount(b)
    await screen.findByRole('searchbox')
    const nav = within(screen.getByRole('navigation', { name: 'Activity bar' }))
    for (const name of ['Explorer', 'Search', 'Source control', 'Run and debug', 'Extensions', 'Testing']) {
      expect(nav.queryByRole('button', { name })).toBeNull()
    }
    expect(screen.queryByText('Programming')).toBeNull()
    fireEvent.keyDown(window, { code: 'Backquote', ctrlKey: true })
    expect(screen.queryByRole('region', { name: 'Panel' })).toBeNull()
    fireEvent.keyDown(window, { code: 'KeyJ', ctrlKey: true })
    expect(screen.getByText('Nothing to show in this panel')).toBeTruthy()
    expect(screen.queryByText('TERMINAL')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Agent' }))
    expect(within(screen.getByRole('main')).getByText('No agent running')).toBeTruthy()
    fireEvent.click(nav.getByRole('button', { name: 'Tasks' }))
    expect(within(screen.getByRole('main')).getByText('This view is not built yet.')).toBeTruthy()
    expect(screen.queryByRole('button', { name: 'Open folder' })).toBeNull()
    fireEvent.click(nav.getByRole('button', { name: 'Brain' }))
    expect(screen.getByRole('searchbox')).toBeTruthy()
    expect(b.workspace).not.toHaveBeenCalled()
    expect(vi.mocked(b.invoke).mock.calls.every(([m]) => ['node.info', 'session.state', 'local.sync_status'].includes(m))).toBe(true)
  })

  it('keeps Search, Ask and sign-out working without a project', async () => {
    const b = bridge({ invoke: vi.fn(async (method: string) => {
      if (method === 'node.info') return { ...info, programming_workspace: false }
      if (method === 'session.state') return signedIn
      if (method === 'local.context') return { slices: [{ id: '1', kind: 'fact', text: 'Search result' }] }
      if (method === 'local.ask') return { answer: 'Answer from the brain', citations: [] }
      return {}
    }) })
    mount(b)
    fireEvent.change(await screen.findByRole('searchbox'), { target: { value: 'query' } })
    fireEvent.click(screen.getByRole('button', { name: 'Search' }))
    expect(await screen.findByText('Search result')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Ask' }))
    expect(await screen.findByText('Answer from the brain')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Sign out' }))
    expect(b.invoke).toHaveBeenCalledWith('session.sign_out')
  })

  it('never activates programming in preview or before sign-in, even when the node supports it', async () => {
    for (const previewShell of [true, false]) {
      const b = bridge({ previewShell, session: previewShell ? signedIn : { state: 'signed_out' }, capability: true })
      const { unmount } = mount(b)
      await screen.findByText(/Local node ready/)
      expect(screen.queryByRole('button', { name: 'Explorer' })).toBeNull()
      expect(b.workspace).not.toHaveBeenCalled()
      unmount()
    }
  })

  it('restores and picks folders only in the enabled shell and keeps company views separate', async () => {
    const b = bridge({ session: signedIn, capability: true })
    mount(b)
    await screen.findByRole('button', { name: 'Explorer' })
    expect(b.workspace).toHaveBeenCalledWith('restore')
    fireEvent.click(within(screen.getByRole('main')).getByRole('button', { name: 'Open folder' }))
    expect(b.workspace).toHaveBeenCalledWith('pick')
    fireEvent.keyDown(window, { code: 'Backquote', ctrlKey: true })
    expect(screen.getByText('TERMINAL')).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Graph' }))
    expect(screen.queryByRole('button', { name: 'Open folder' })).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Brain' }))
    expect(screen.getByRole('searchbox')).toBeTruthy()
  })

  it('ignores a delayed opt-in reply from a node that has restarted', async () => {
    let status!: (s: string) => void
    let resolveOld!: (v: unknown) => void
    const old = new Promise((resolve) => { resolveOld = resolve })
    const b = bridge({ session: signedIn, capability: false, onNodeStatus: (cb) => {
      status = cb
      return () => undefined
    } })
    vi.mocked(b.invoke).mockImplementationOnce(() => old)
    mount(b)
    await act(async () => {
      status('restarting')
      status('ready')
    })
    expect(screen.getByRole('searchbox')).toBeTruthy()
    await act(async () => resolveOld({ ...info, programming_workspace: true }))
    expect(screen.getByRole('searchbox')).toBeTruthy()
    expect(b.workspace).not.toHaveBeenCalled()
  })

  it('recovers Brain when a replacement node answers late without a ready event', async () => {
    let status!: (s: string) => void
    const b = bridge({ session: signedIn, onNodeStatus: cb => {
      status = cb
      return () => undefined
    } })
    vi.useFakeTimers()
    try {
      mount(b)
      act(() => status('restarting'))
      vi.mocked(b.invoke).mockRejectedValueOnce(new Error('still starting'))
      await act(async () => { await vi.advanceTimersByTimeAsync(3000) })
      expect(screen.queryByRole('searchbox')).toBeNull()
      await act(async () => { await vi.advanceTimersByTimeAsync(3000) })
      expect(screen.getByRole('searchbox')).toBeTruthy()
      expect(b.workspace).not.toHaveBeenCalled()
    } finally {
      vi.useRealTimers()
    }
  })

  it('drops coding subscriptions and a pending agent start when the node restarts without the workspace', async () => {
    let status!: (s: string) => void
    let enabled = true
    let finishStart!: (v: unknown) => void
    const pending = new Promise((resolve) => { finishStart = resolve })
    const off = vi.fn()
    const b = bridge({
      onNodeStatus: (cb) => {
        status = cb
        return () => undefined
      },
      onNodeEvent: () => off,
      workspace: async () => ({ root: '/fixture', name: 'fixture' }),
      invoke: vi.fn(async (method: string) => {
        if (method === 'node.info') return { ...info, programming_workspace: enabled }
        if (method === 'session.state') return signedIn
        if (method === 'local.fs.list') return { entries: [] }
        if (method === 'local.sync_status') return { scopes: [] }
        if (method === 'local.agent.providers') return { providers: [
          { harness: 'kiro', name: 'Kiro', status: { installed: true, auth: 'signed_in', models: [] } },
        ] }
        if (method === 'local.agent.start') return pending
        throw new Error('unexpected ' + method)
      }),
    })
    mount(b)
    await screen.findByLabelText('Coding CLI')
    fireEvent.change(screen.getByLabelText('Message the agent'), { target: { value: 'fixture' } })
    fireEvent.click(screen.getByRole('button', { name: 'Send' }))
    expect(b.invoke).toHaveBeenCalledWith('local.agent.start', expect.anything())
    act(() => status('restarting'))
    expect(off).toHaveBeenCalled()
    enabled = false
    await act(async () => status('ready'))
    await act(async () => finishStart({ id: 7 }))
    expect(screen.getByRole('searchbox')).toBeTruthy()
    expect(screen.queryByLabelText('Coding CLI')).toBeNull()
    expect(b.invoke).not.toHaveBeenCalledWith('local.agent.prompt', expect.anything())
  })

  it('every control has an accessible name', async () => {
    mount(bridge({ previewShell: true }))
    await screen.findByRole('navigation', { name: 'Activity bar' })
    for (const b of screen.getAllByRole('button')) expect((b.getAttribute('aria-label') ?? b.textContent ?? '').trim(), b.outerHTML).not.toBe('')
    for (const s of screen.getAllByRole('separator')) expect(s.getAttribute('aria-label')).toBeTruthy()
  })

  it('toggles panes from the keyboard with Ctrl and shows Ctrl, not the Mac key, on Windows and Linux', async () => {
    mount(bridge({ previewShell: true }))
    await screen.findByRole('navigation', { name: 'Activity bar' })
    expect(screen.getByText('Ctrl+K')).toBeTruthy()
    expect(screen.getByRole('complementary', { name: /sidebar/ })).toBeTruthy()
    fireEvent.keyDown(window, { code: 'KeyB', ctrlKey: true })
    expect(screen.queryByRole('complementary', { name: /sidebar/ })).toBeNull()
    fireEvent.keyDown(window, { code: 'KeyJ', ctrlKey: true })
    expect(screen.getByRole('region', { name: 'Panel' })).toBeTruthy()
    fireEvent.keyDown(window, { code: 'KeyB', ctrlKey: true, altKey: true })
    expect(screen.queryByRole('complementary', { name: 'Agent pane' })).toBeNull()
  })

  it('switches the sidebar when an activity bar view is chosen', async () => {
    mount(bridge({ previewShell: true }))
    const nav = await screen.findByRole('navigation', { name: 'Activity bar' })
    fireEvent.click(within(nav).getByRole('button', { name: 'Tasks' }))
    expect(screen.getByRole('complementary', { name: 'Tasks sidebar' })).toBeTruthy()
    fireEvent.click(within(nav).getByRole('button', { name: 'Brain' }))
    expect(within(screen.getByRole('complementary', { name: 'Brain sidebar' })).getByRole('heading', { name: 'BRAIN' })).toBeTruthy()
    expect(within(nav).getByRole('button', { name: 'Brain' }).getAttribute('aria-current')).toBe('page')
  })

  it('resizes with the keyboard within the limits', async () => {
    mount(bridge({ previewShell: true }))
    const sep = await screen.findByRole('separator', { name: 'Resize sidebar' })
    expect(sep.getAttribute('aria-valuenow')).toBe('264')
    fireEvent.keyDown(sep, { key: 'ArrowRight' })
    expect(screen.getByRole('separator', { name: 'Resize sidebar' }).getAttribute('aria-valuenow')).toBe('280')
    fireEvent.keyDown(sep, { key: 'End' })
    expect(screen.getByRole('separator', { name: 'Resize sidebar' }).getAttribute('aria-valuenow')).toBe('420')
  })
})

describe('window controls', () => {
  it('are drawn on Linux and call the bridge', async () => {
    const b = bridge({ previewShell: true })
    mount(b)
    await screen.findByRole('navigation', { name: 'Activity bar' })
    fireEvent.click(screen.getByRole('button', { name: 'Minimise' }))
    fireEvent.click(screen.getByRole('button', { name: 'Maximise' }))
    fireEvent.click(screen.getByRole('button', { name: 'Close' }))
    expect(vi.mocked(b.windowControl).mock.calls.map((c) => c[0])).toEqual(['minimize', 'maximize', 'close'])
  })

  it('are left to Windows, which draws its own', async () => {
    mount(bridge({ previewShell: true, platform: 'win32' }))
    await screen.findByRole('navigation', { name: 'Activity bar' })
    expect(screen.queryByRole('button', { name: 'Close' })).toBeNull()
    expect(screen.getByText('Ctrl+K')).toBeTruthy()
  })

  it('show on the sign-in screen too', async () => {
    mount(bridge())
    await screen.findByRole('heading', { name: 'Sign in to Library' })
    expect(screen.getByRole('button', { name: 'Close' })).toBeTruthy()
  })
})

describe('connection status', () => {
  const at = (link: string) => ({ state: 'signed_in', tenant_id: 't', user_id: 'u', link })

  it('says in words how the connection to Library is doing', async () => {
    for (const [link, words] of [
      ['online', 'Connected'],
      ['connecting', 'Connecting'],
      ['offline', 'Offline, working from this computer'],
      ['update_required', 'Update Library to reconnect'],
    ] as const) {
      const { unmount } = mount(bridge({ session: at(link) }))
      expect(await screen.findByText(words)).toBeTruthy()
      unmount()
    }
  })

  it('shows no connection status before anyone is signed in', async () => {
    mount(bridge())
    await screen.findByRole('heading', { name: 'Sign in to Library' })
    expect(screen.queryByText('Connected')).toBeNull()
    expect(screen.queryByText(/Offline/)).toBeNull()
  })
})
