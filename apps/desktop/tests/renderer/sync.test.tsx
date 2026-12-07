// @vitest-environment jsdom
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { App } from '../../src/renderer/App'
import type { LibraryBridge } from '../../src/shared/bridge'
import { syncLabel } from '../../src/renderer/sync-status'

function bridge(scopes: unknown[] | 'fail'): LibraryBridge {
  return {
    invoke: vi.fn(async (m: string) => {
      if (m === 'node.info') return { name: 'library-node', version: '0.0.1', protocol: 1, platform: 'linux-x86_64' }
      if (m === 'session.state') return { state: 'signed_in', link: 'online', tenant_id: 't', user_id: 'u' }
      if (m === 'local.sync_status') {
        if (scopes === 'fail') throw new Error('locked')
        return { scopes }
      }
      return {}
    }),
    onNodeStatus: () => () => undefined,
    onNodeEvent: () => () => undefined,
    workspace: vi.fn(async () => null),
    platform: 'linux',
    previewShell: false,
    windowControl: vi.fn(async () => undefined),
  }
}

describe('scope badge and sync status', () => {
  it('counts synced scopes and opens a panel with each scope in words', async () => {
    window.library = bridge([
      { scope_id: '11111111-aaaa-4aaa-8aaa-aaaaaaaaaaaa', applied_seq: 42, healthy: true, key_version: 2 },
      { scope_id: '22222222-bbbb-4bbb-8bbb-bbbbbbbbbbbb', applied_seq: 7, healthy: true, key_version: 1 },
    ])
    render(<App />)
    const badge = await screen.findByRole('button', { name: /2 scopes synced/ })
    expect(badge.getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(badge)
    const panel = await screen.findByRole('dialog', { name: 'Sync status' })
    expect(panel.textContent).toContain('11111111')
    expect(panel.textContent).toContain('42')
    expect(panel.textContent).toContain('Verified')
  })

  it('says when a scope needs repair, and when the brain is locked', async () => {
    window.library = bridge([{ scope_id: '33333333-cccc-4ccc-8ccc-cccccccccccc', applied_seq: 3, healthy: false, key_version: 1 }])
    render(<App />)
    await screen.findByRole('button', { name: /1 scope needs repair/ })
    expect(syncLabel({ state: 'unavailable' }).text).toBe('Local brain locked')
    expect(syncLabel({ state: 'ready', scopes: [] }).tone).toBe('warn')
  })

  it('shows no badge to someone signed out', async () => {
    const b = bridge([])
    b.invoke = vi.fn(async (m: string) => (m === 'node.info' ? { name: 'library-node', version: '0.0.1', protocol: 1, platform: 'linux' } : m === 'session.state' ? { state: 'signed_out' } : {}))
    window.library = b
    render(<App />)
    await waitFor(() => expect(screen.queryByText(/Local node ready/)).not.toBeNull())
    expect(screen.queryByRole('button', { name: /scope/ })).toBeNull()
    expect((b.invoke as ReturnType<typeof vi.fn>).mock.calls.some((c) => c[0] === 'local.sync_status')).toBe(false)
  })
})

describe('Brain results after access changes', () => {
  const removed = { scope_id: '11111111-aaaa-4aaa-8aaa-aaaaaaaaaaaa', applied_seq: 4, healthy: true, key_version: 1 }
  const retained = { ...removed, scope_id: '22222222-bbbb-4bbb-8bbb-bbbbbbbbbbbb' }
  const slice = { id: '33333333-cccc-4ccc-8ccc-cccccccccccc', scope_id: removed.scope_id, kind: 'fact', text: 'Fixture source', source: null, score: 1 }
  const hit = { ...slice, id: '44444444-dddd-4ddd-8ddd-dddddddddddd', text: 'Fixture search hit' }
  const answer = { answer: 'Fixture answer', citations: [slice], taint: 'external' }

  afterEach(() => { vi.useRealTimers() })

  // Exercise the existing session and sync polls. No push arrives in these cases.
  async function openBrain(ask: Promise<typeof answer> = Promise.resolve(answer)) {
    vi.useFakeTimers()
    const node = { user: 'first', scopes: [removed, retained], lastSessionRead: '' }
    const b = bridge([])
    const fallback = b.invoke
    b.invoke = async (method, params) => {
      if (method === 'session.state') {
        node.lastSessionRead = node.user
        return { state: 'signed_in', link: 'online', tenant_id: 'same-tenant', user_id: node.user }
      }
      if (method === 'local.sync_status') return { scopes: node.scopes }
      if (method === 'local.context') return { slices: [hit], taint: 'external' }
      if (method === 'local.ask') return ask
      return fallback(method, params)
    }
    window.library = b
    await act(async () => { render(<App />) })
    expect(screen.getByRole('button', { name: '2 scopes synced' })).toBeTruthy()
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'fixture' } })
    return node
  }

  async function poll(node: Awaited<ReturnType<typeof openBrain>>, change: string) {
    if (change === 'removed scope') node.scopes = [retained]
    if (change === 'different member') node.user = 'second'
    await act(async () => { await vi.advanceTimersByTimeAsync(10_000) })
    expect(node.lastSessionRead).toBe(node.user)
    if (change === 'removed scope') expect(screen.getByRole('button', { name: '1 scope synced' })).toBeTruthy()
  }

  function visibleResults() {
    return {
      search: !!screen.queryByText(hit.text),
      answer: !!screen.queryByText(answer.answer),
      citation: !!screen.queryByText(slice.text),
    }
  }

  it.each(['removed scope', 'different member'])('clears displayed Search, Ask and citations after polling with %s', async change => {
    const node = await openBrain()
    for (const name of ['Search', 'Ask']) {
      await act(async () => { fireEvent.click(screen.getByRole('button', { name })) })
    }
    expect(visibleResults()).toEqual({ search: true, answer: true, citation: true })
    await poll(node, change)
    expect(visibleResults()).toEqual({ search: false, answer: false, citation: false })
  })

  it.each(['removed scope', 'different member', 'unchanged access'])('handles a delayed Ask after polling with %s', async change => {
    let finish!: (value: typeof answer) => void
    const node = await openBrain(new Promise(resolve => { finish = resolve }))
    fireEvent.click(screen.getByRole('button', { name: 'Ask' }))
    expect(screen.getByRole('button', { name: 'Thinking' })).toBeTruthy()
    await poll(node, change)
    await act(async () => { finish(answer) })
    const allowed = change === 'unchanged access'
    expect(visibleResults()).toEqual({ search: false, answer: allowed, citation: allowed })
  })
})
