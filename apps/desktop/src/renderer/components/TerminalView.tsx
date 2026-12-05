import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import { useEffect, useRef, useState } from 'react'
import type { LibraryBridge } from '../../shared/bridge'
import { errorText } from '../workbench'

function decode(b64: string): Uint8Array {
  const s = atob(b64)
  const out = new Uint8Array(s.length)
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i)
  return out
}

function theme(): Record<string, string> {
  const css = getComputedStyle(document.documentElement)
  const v = (n: string) => css.getPropertyValue(n).trim()
  return { background: v('--surface-1'), foreground: v('--ink'), cursor: v('--accent'), selectionBackground: v('--accent-soft') }
}

/** One shell in the project folder, run by the local node in a pseudo-terminal. */
export default function TerminalView({ bridge, root }: { bridge: LibraryBridge; root: string }) {
  const host = useRef<HTMLDivElement>(null)
  const [run, setRun] = useState(0)
  const [exited, setExited] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!host.current) return
    setExited(false)
    setError(null)
    const css = getComputedStyle(document.documentElement)
    const term = new Terminal({
      fontFamily: css.getPropertyValue('--font-mono').trim() || 'monospace',
      fontSize: 13,
      lineHeight: 1.2,
      cursorBlink: true,
      scrollback: 5000,
      theme: theme(),
    })
    const fit = new FitAddon()
    term.loadAddon(fit)
    term.open(host.current)
    try {
      fit.fit()
    } catch {
      // Not laid out yet; the resize observer fits it.
    }
    let id: number | null = null
    let closed = false
    // Output can arrive before the open call returns its id.
    const early = new Map<number, Uint8Array[]>()
    const off = bridge.onNodeEvent((name, raw) => {
      const p = (raw ?? {}) as { id?: number; data?: string }
      if (typeof p.id !== 'number') return
      if (name === 'terminal.output' && typeof p.data === 'string') {
        if (id === null) early.set(p.id, [...(early.get(p.id) ?? []), decode(p.data)])
        else if (p.id === id) term.write(decode(p.data))
      } else if (name === 'terminal.exited' && p.id === id) {
        term.write('\r\n\x1b[2m[The shell ended. Press Restart to start another.]\x1b[0m\r\n')
        id = null
        setExited(true)
      }
    })
    bridge.invoke('local.terminal.open', { cols: term.cols, rows: term.rows }).then(
      (r) => {
        const got = (r as { id: number }).id
        if (closed) {
          bridge.invoke('local.terminal.close', { id: got }).catch(() => undefined)
          return
        }
        id = got
        for (const chunk of early.get(got) ?? []) term.write(chunk)
        early.clear()
        term.focus()
      },
      (e: unknown) => setError(errorText(e)),
    )
    const input = term.onData((data) => {
      if (id !== null) bridge.invoke('local.terminal.input', { id, data }).catch(() => undefined)
    })
    const resize = term.onResize(({ cols, rows }) => {
      if (id !== null) bridge.invoke('local.terminal.resize', { id, cols, rows }).catch(() => undefined)
    })
    const ro = new ResizeObserver(() => {
      try {
        fit.fit()
      } catch {
        // Hidden; fitted when shown.
      }
    })
    ro.observe(host.current)
    return () => {
      closed = true
      ro.disconnect()
      input.dispose()
      resize.dispose()
      off()
      if (id !== null) bridge.invoke('local.terminal.close', { id }).catch(() => undefined)
      term.dispose()
    }
  }, [bridge, root, run])

  return (
    <div className="terminal-view">
      <div ref={host} className="terminal-host" aria-label="Terminal" />
      {exited || error ? (
        <div className="terminal-bar">
          {error ? <span role="alert">{error}</span> : null}
          <button type="button" className="btn" onClick={() => setRun((n) => n + 1)}>
            Restart
          </button>
        </div>
      ) : null}
    </div>
  )
}
