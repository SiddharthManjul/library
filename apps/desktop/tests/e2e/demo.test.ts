// The whole app against a running dev server (`just serve`): sign in through the form, see the scopes sync,
// search the brain. Skips when no server answers at LIBRARY_DEMO_URL (default http://127.0.0.1:8080).
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { _electron as electron, type ElectronApplication } from 'playwright-core'
import { afterAll, describe, expect, it } from 'vitest'
import { electronTestEnv } from './provider-env'

const root = join(__dirname, '..', '..')
const url = process.env['LIBRARY_DEMO_URL'] ?? 'http://127.0.0.1:8080'
const exe = process.platform === 'win32' ? 'library-node.exe' : 'library-node'
const nodeBin = join(root, '..', '..', 'target', 'debug', exe)
let app: ElectronApplication | undefined
const dir = mkdtempSync(join(tmpdir(), 'library-demo-'))

async function serverUp(): Promise<boolean> {
  try {
    return (await fetch(`${url}/healthz`)).ok
  } catch {
    return false
  }
}

afterAll(async () => {
  await app?.close()
  rmSync(dir, { recursive: true, force: true })
})

describe('demo flow', () => {
  it('signs in, syncs the demo scopes and finds facts in the local brain', async (ctx) => {
    if (!(await serverUp())) ctx.skip()
    app = await electron.launch({
      args: [join(root, 'out/main/index.js'), '--no-sandbox'],
      cwd: root,
      env: { ...electronTestEnv(process.env), LIBRARY_NODE_PATH: nodeBin, LIBRARY_GATEWAY_URL: url, LIBRARY_DEV_KEYCHAIN_FILE: join(dir, 'keychain.json'), LIBRARY_DATA_DIR: join(dir, 'data'), LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK: '1' },
    })
    const page = await app.firstWindow()
    await page.getByLabel('Email').fill(`demo-${Date.now()}@demo.test`)
    await page.getByLabel('Name').fill('Demo Member')
    await page.getByRole('button', { name: 'Sign in to the demo company' }).click()
    await expect.poll(async () => (await page.getByRole('button', { name: /scopes synced/ }).count()) > 0, { timeout: 90_000, interval: 1000 }).toBe(true)
    // Brain must be immediately usable without selecting a view or opening a folder.
    expect(await page.getByRole('button', { name: 'Brain', exact: true }).getAttribute('aria-current')).toBe('page')
    await page.getByLabel('Search or ask').fill('checkout timeout europe')
    await page.getByRole('region', { name: 'Company brain' }).getByRole('button', { name: 'Search', exact: true }).click()
    const results = page.getByRole('list', { name: 'Results' })
    await expect.poll(async () => (await results.textContent()) ?? '', { timeout: 20_000 }).toContain('checkout')
    await page.getByRole('button', { name: /scopes synced/ }).click()
    const panel = page.getByRole('dialog', { name: 'Sync status' })
    expect(await panel.textContent()).toContain('Verified')
    await page.getByRole('button', { name: /scopes synced/ }).click()
    // Stage 1.1 isolates real providers. Ask must still reach its normal no-model response.
    await page.getByRole('button', { name: 'Ask', exact: true }).click()
    await page.getByText('No verified model is set up for answers.', { exact: false }).waitFor()
    await page.getByRole('button', { name: 'Sign out' }).click()
    await page.getByRole('heading', { name: 'Sign in to Library' }).waitFor()
  })
})
