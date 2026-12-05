/** An inherited flag alone must never turn an ordinary test into a paid provider run. */
export function liveIdeRequested(source: NodeJS.ProcessEnv): boolean {
  if (source.npm_lifecycle_event !== 'test:e2e:live') return false
  if (source.LIBRARY_E2E_AGENT !== '1') throw new Error('Set LIBRARY_E2E_AGENT=1 to confirm live CLI usage.')
  if (source.CI || source.GITHUB_ACTIONS || source.LIBRARY_DISABLE_PROVIDERS === '1') {
    throw new Error('Live coding tests cannot run in CI or with providers disabled.')
  }
  return true
}

export function electronTestEnv(source: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  return { ...source, LIBRARY_DISABLE_PROVIDERS: '1', LIBRARY_ENABLE_PROGRAMMING_WORKSPACE: '0' }
}
