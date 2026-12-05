// The programming workspace against a running dev server (`just serve`): open a project, edit and save a file,
// run a command in the terminal, and (with LIBRARY_E2E_AGENT=1, which spends the member's CLI usage) have the
// coding agent create a file. Skips when no server answers at LIBRARY_DEMO_URL.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { _electron as electron, type ElectronApplication } from 'playwright-core'
import { afterAll, describe, expect, it } from 'vitest'
const root = join(__dirname, '..', '..')
const url = process.env['LIBRARY_DEMO_URL'] ?? 'http://127.0.0.1:8080'
const exe = process.platform === 'win32' ? 'library-node.exe' : 'library-node'
const nodeBin = join(root, '..', '..', 'target', 'debug', exe)
const shots = join(__dirname, 'shots')
let app: ElectronApplication | undefined
const dir = mkdtempSync(join(tmpdir(), 'library-ide-'))
const project = join(dir, 'project')
mkdirSync(join(project, 'src'), { recursive: true })
writeFileSync(join(project, 'src', 'hello.ts'), "export const hello = 'world'\n")
writeFileSync(join(project, 'README.md'), '# Demo project\n')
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
describe('programming workspace', () => {
  it('opens a project, edits and saves a file, runs the terminal and talks to the coding agent', async (ctx) => {
    if (!(await serverUp())) ctx.skip()
    app = await electron.launch({
      args: [join(root, 'out/main/index.js'), '--no-sandbox'],
      cwd: root,
      env: {
        ...process.env,
        LIBRARY_NODE_PATH: nodeBin,
        LIBRARY_GATEWAY_URL: url,
        LIBRARY_DEV_KEYCHAIN_FILE: join(dir, 'keychain.json'),
        LIBRARY_DATA_DIR: join(dir, 'data'),
        LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK: '1',
        LIBRARY_DEV_WORKSPACE: project,
      },
    })
    const page = await app.firstWindow()
    const problems: string[] = []
    page.on('console', (m) => {
      if (m.type() === 'error') problems.push(m.text())
    })
    page.on('pageerror', (e) => problems.push(String(e)))
    await page.getByLabel('Email').fill(`ide-${Date.now()}@demo.test`)
    await page.getByLabel('Name').fill('IDE Member')
    await page.getByRole('button', { name: 'Sign in to the demo company' }).click()

    // Explorer: the project's files, folders first.
    const tree = page.getByRole('tree', { name: 'Files' })
    await tree.getByRole('button', { name: 'src' }).click({ timeout: 60_000 })
    await tree.getByRole('button', { name: 'hello.ts' }).click()

    // Editor: Monaco shows the file; an edit marks the tab unsaved and Ctrl+S writes it to disk.
    const lines = page.locator('.monaco-editor .view-lines')
    await expect.poll(async () => (await lines.textContent()) ?? '', { timeout: 30_000 }).toContain('hello')
    await lines.click()
    await page.keyboard.press('Control+End')
    await page.keyboard.type('export const edited = true')
    await page.getByRole('tab', { name: /hello\.ts/ }).getByLabel('unsaved').waitFor()
    await page.keyboard.press('Control+s')
    await expect.poll(() => readFileSync(join(project, 'src', 'hello.ts'), 'utf8'), { timeout: 10_000 }).toContain('export const edited = true')
    await expect.poll(async () => page.getByRole('tab', { name: /hello\.ts/ }).getByLabel('unsaved').count()).toBe(0)
    await page.screenshot({ path: join(shots, 'ide-editor.png') })

    // Terminal: the member's shell in the project folder.
    await page.keyboard.press('Control+j')
    const term = page.locator('.xterm')
    await term.waitFor({ timeout: 30_000 })
    await term.click()
    await page.keyboard.type(process.platform === 'win32' ? 'Write-Output (6*7)' : 'echo $((6*7)) && pwd')
    await page.keyboard.press('Enter')
    const rows = page.locator('.xterm-rows')
    await expect.poll(async () => (await rows.textContent()) ?? '', { timeout: 30_000 }).toContain('42')
    await page.screenshot({ path: join(shots, 'ide-terminal.png') })

    // Agent: the CLIs on this computer are listed with their models.
    const cli = page.getByLabel('Coding CLI', { exact: true })
    await cli.waitFor({ timeout: 120_000 })
    const options = await cli.locator('option').allTextContents()
    expect(options.join(' ')).toMatch(/Kiro|Grok/)

    if (process.env['LIBRARY_E2E_AGENT'] === '1') {
      if (process.env['LIBRARY_E2E_HARNESS']) await cli.selectOption(process.env['LIBRARY_E2E_HARNESS'])
      await page.getByLabel('Message the agent').fill('Create a new file named agent.txt in the project root containing exactly the text library-ok. Do nothing else.')
      await page.getByRole('button', { name: 'Send' }).click()
      // Writing inside the project needs no approval; if the agent reaches for the shell instead, allow it.
      const target = join(project, 'agent.txt')
      const deadline = Date.now() + 240_000
      while (!existsSync(target) && Date.now() < deadline) {
        const allow = page.getByRole('group', { name: 'Permission request' }).getByRole('button', { name: /^(Allow|Yes|Approve)/ })
        if ((await allow.count()) > 0) await allow.first().click()
        await page.waitForTimeout(1000)
      }
      expect(readFileSync(target, 'utf8')).toContain('library-ok')
      await expect.poll(async () => page.getByRole('button', { name: 'Send' }).count(), { timeout: 120_000 }).toBe(1)
      await tree.getByRole('button', { name: 'agent.txt' }).waitFor({ timeout: 30_000 })
      await page.screenshot({ path: join(shots, 'ide-agent.png') })
    }
    // Nothing broke in the renderer: no blocked worker, style or script.
    expect(problems.filter((p) => /Content Security Policy|Refused|Uncaught|Could not create web worker/i.test(p))).toEqual([])
  })
})
