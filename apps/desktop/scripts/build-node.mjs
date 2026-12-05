// The desktop uses fixed paths. A custom Cargo target must never leave tests
// running an older binary that ignores LIBRARY_DISABLE_PROVIDERS.
import { execFileSync } from 'node:child_process'
import { realpathSync } from 'node:fs'
import { resolve } from 'node:path'
import process from 'node:process'

const release = process.argv.includes('--release')
const target = resolve('../../target')
const name = process.platform === 'win32' ? 'library-node.exe' : 'library-node'
const expected = resolve(target, release ? 'release' : 'debug', name)
const output = execFileSync('cargo', [
  'build', '-p', 'library-node', '--bin', 'library-node', '--target-dir', target,
  '--message-format=json-render-diagnostics', ...(release ? ['--release'] : []),
], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 32 * 1024 * 1024 })

const binary = output.trim().split('\n').map(line => JSON.parse(line))
  .find(item => item.reason === 'compiler-artifact' && item.target.name === 'library-node' && item.executable)
if (!binary || realpathSync.native(binary.executable) !== realpathSync.native(expected)) {
  throw new Error('Cargo did not build the node at the desktop launch path. Check the configured build target.')
}
