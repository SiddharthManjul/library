/**
 * The environment the local node starts with. Nothing is inherited by default: the node holds the member's
 * session, so it gets only what it needs to find its keychain, reach the network (including a company
 * proxy) and write temporary files.
 */

/** What every build passes through when it is set. */
const ALWAYS = [
  'PATH',
  // This switch can only disable provider discovery, including in packaged smoke tests.
  'LIBRARY_DISABLE_PROVIDERS',
  // Where the user's own data and the OS keychain live.
  'HOME', 'USER', 'LOGNAME', 'XDG_RUNTIME_DIR', 'DBUS_SESSION_BUS_ADDRESS',
  'USERPROFILE', 'APPDATA', 'LOCALAPPDATA', 'SystemRoot', 'SYSTEMROOT', 'ComSpec', 'TEMP', 'TMP', 'TMPDIR',
  // What the member's shell and coding CLIs need to behave as they do in any terminal: system folders,
  // locale and the usual toolchain homes. None of these carries a secret.
  'PATHEXT', 'windir', 'WINDIR', 'SystemDrive', 'ProgramFiles', 'ProgramFiles(x86)', 'ProgramW6432', 'ProgramData',
  'CommonProgramFiles', 'CommonProgramFiles(x86)', 'CommonProgramW6432', 'PUBLIC', 'HOMEDRIVE', 'HOMEPATH',
  'USERNAME', 'USERDOMAIN', 'COMPUTERNAME', 'OS', 'PROCESSOR_ARCHITECTURE', 'NUMBER_OF_PROCESSORS', 'PSModulePath',
  'SHELL', 'LANG', 'LANGUAGE', 'LC_ALL', 'LC_CTYPE', 'TERM', 'COLORTERM', 'DISPLAY', 'WAYLAND_DISPLAY',
  'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_CACHE_HOME', 'XDG_STATE_HOME', 'XDG_SESSION_TYPE', 'XDG_DATA_DIRS',
  'CARGO_HOME', 'RUSTUP_HOME', 'NVM_HOME', 'NVM_SYMLINK', 'NVM_DIR', 'FNM_DIR', 'PNPM_HOME', 'GOPATH', 'GOROOT', 'JAVA_HOME',
  // Company proxies, so the node's connection works on a managed network.
  'HTTPS_PROXY', 'HTTP_PROXY', 'NO_PROXY', 'ALL_PROXY', 'https_proxy', 'http_proxy', 'no_proxy', 'all_proxy',
] as const

/**
 * Passed only by development builds. An installed app must not let an environment variable point the node at
 * another server or at a plaintext secret file.
 */
const DEV_ONLY = ['LIBRARY_GATEWAY_URL', 'LIBRARY_DEV_KEYCHAIN_FILE', 'RUST_LOG', 'LIBRARY_DATA_DIR', 'LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK', 'LIBRARY_ASK_MODEL'] as const

export function nodeEnv(source: Readonly<Record<string, string | undefined>>, isPackaged: boolean): Record<string, string> {
  const names: readonly string[] = isPackaged ? ALWAYS : [...ALWAYS, ...DEV_ONLY]
  const out: Record<string, string> = {}
  for (const name of names) {
    const v = source[name]
    if (v !== undefined) out[name] = v
  }
  if (!isPackaged && source.LIBRARY_PREVIEW_SHELL !== '1' && source.LIBRARY_ENABLE_PROGRAMMING_WORKSPACE === '1') {
    out.LIBRARY_ENABLE_PROGRAMMING_WORKSPACE = '1'
  }
  return out
}
