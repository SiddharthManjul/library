// @vitest-environment jsdom
import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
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
