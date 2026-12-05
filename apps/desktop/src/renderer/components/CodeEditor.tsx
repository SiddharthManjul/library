import { useEffect, useRef, useState } from 'react'
import type { LibraryBridge } from '../../shared/bridge'
import { applyTheme, monaco } from '../monaco'
import { errorText, type Workbench } from '../workbench'

interface Doc {
  model: monaco.editor.ITextModel
  saved: number
  view: monaco.editor.ICodeEditorViewState | null
}

/** Open documents, kept across remounts (the panel can be maximised over the editor and back). */
const docs = new Map<string, Doc>()
const opened: { root: string | null } = { root: null }

function uri(path: string): monaco.Uri {
  return monaco.Uri.from({ scheme: 'file', path: '/' + path })
}

/** The Monaco editor for the active tab. Ctrl+S saves through the node; an agent's edits reload clean files. */
export default function CodeEditor({ bridge, wb }: { bridge: LibraryBridge; wb: Workbench }) {
  const host = useRef<HTMLDivElement>(null)
  const editor = useRef<monaco.editor.IStandaloneCodeEditor | null>(null)
  const current = useRef<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const wbRef = useRef(wb)
  useEffect(() => {
    wbRef.current = wb
  })

  // A different project: drop every document of the old one.
  const root = wb.workspace?.root ?? null
  useEffect(() => {
    if (opened.root === root) return
    for (const d of docs.values()) d.model.dispose()
    docs.clear()
    opened.root = root
  }, [root])
  const save = async () => {
    const path = current.current
    const d = path ? docs.get(path) : undefined
    if (!path || !d) return
    setSaving(true)
    setError(null)
    try {
      const version = d.model.getAlternativeVersionId()
      await bridge.invoke('local.fs.write', { path, text: d.model.getValue() })
      d.saved = version
      wbRef.current.setDirty(path, d.model.getAlternativeVersionId() !== d.saved)
    } catch (e) {
      setError(errorText(e))
    } finally {
      setSaving(false)
    }
  }
  const saveRef = useRef(save)
  useEffect(() => {
    saveRef.current = save
  })
  useEffect(() => {
    if (!host.current) return
    applyTheme()
    const ed = monaco.editor.create(host.current, {
      model: null,
      automaticLayout: true,
      fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--font-mono').trim() || 'monospace',
      fontSize: 13,
      lineHeight: 20,
      minimap: { enabled: true },
      scrollBeyondLastLine: false,
      renderWhitespace: 'selection',
      tabSize: 2,
      theme: 'library',
    })
    ed.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => void saveRef.current())
    editor.current = ed
    // Theme switches restyle the editor too.
    const obs = new MutationObserver(applyTheme)
    obs.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] })
    return () => {
      obs.disconnect()
      const path = current.current
      const d = path ? docs.get(path) : undefined
      if (d) d.view = ed.saveViewState()
      ed.dispose()
      editor.current = null
    }
  }, [])

  // Show the active tab's document, reading it first if it is new.
  useEffect(() => {
    const ed = editor.current
    const path = wb.active
    if (!ed) return
    const prev = current.current
    const pd = prev ? docs.get(prev) : undefined
    if (pd) pd.view = ed.saveViewState()
    current.current = path
    setError(null)
    if (!path) {
      ed.setModel(null)
      return
    }
    const show = (d: Doc) => {
      if (current.current !== path) return
      ed.setModel(d.model)
      if (d.view) ed.restoreViewState(d.view)
      ed.focus()
    }
    const existing = docs.get(path)
    if (existing) return show(existing)
    ed.setModel(null)
    let live = true
    bridge.invoke('local.fs.read', { path }).then(
      (r) => {
        if (!live || docs.has(path)) return
        const model = monaco.editor.createModel((r as { text: string }).text, undefined, uri(path))
        const d: Doc = { model, saved: model.getAlternativeVersionId(), view: null }
        model.onDidChangeContent(() => wbRef.current.setDirty(path, model.getAlternativeVersionId() !== d.saved))
        docs.set(path, d)
        show(d)
      },
      (e: unknown) => live && setError(errorText(e)),
    )
    return () => {
      live = false
    }
  }, [wb.active, bridge])

  // Closed tabs release their documents.
  useEffect(() => {
    for (const [path, d] of docs) {
      if (!wb.tabs.includes(path)) {
        d.model.dispose()
        docs.delete(path)
      }
    }
  }, [wb.tabs])

  // The agent changed files: reload the ones open here that have no unsaved edits.
  useEffect(() => {
    for (const path of wb.changed.paths) {
      const d = docs.get(path)
      if (!d || d.model.getAlternativeVersionId() !== d.saved) continue
      bridge.invoke('local.fs.read', { path }).then(
        (r) => {
          const text = (r as { text: string }).text
          if (d.model.isDisposed() || d.model.getValue() === text) return
          d.model.pushEditOperations([], [{ range: d.model.getFullModelRange(), text }], () => null)
          d.saved = d.model.getAlternativeVersionId()
          wbRef.current.setDirty(path, false)
        },
        () => undefined,
      )
    }
  }, [wb.changed, bridge])

  return (
    <div className="code-editor">
      <div ref={host} className="code-editor-host" aria-label={wb.active ? `Editor: ${wb.active}` : 'Editor'} />
      {error ? (
        <p className="editor-error" role="alert">
          {error}
        </p>
      ) : null}
      {saving ? <span className="editor-saving">Saving…</span> : null}
    </div>
  )
}
