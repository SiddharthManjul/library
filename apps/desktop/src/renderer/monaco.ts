// Monaco with its language workers, bundled with the app (no CDN, no remote content).
import * as monaco from 'monaco-editor'
import EditorWorker from 'monaco-editor/editor/editor.worker?worker'
import CssWorker from 'monaco-editor/language/css/css.worker?worker'
import HtmlWorker from 'monaco-editor/language/html/html.worker?worker'
import JsonWorker from 'monaco-editor/language/json/json.worker?worker'
import TsWorker from 'monaco-editor/language/typescript/ts.worker?worker'

declare global {
  interface Window {
    MonacoEnvironment?: { getWorker(id: string, label: string): Worker }
  }
}

window.MonacoEnvironment = {
  getWorker(_id: string, label: string): Worker {
    if (label === 'json') return new JsonWorker()
    if (label === 'css' || label === 'scss' || label === 'less') return new CssWorker()
    if (label === 'html' || label === 'handlebars' || label === 'razor') return new HtmlWorker()
    if (label === 'typescript' || label === 'javascript') return new TsWorker()
    return new EditorWorker()
  },
}

/** Which brand token colours each editor colour. */
const COLOURS: Record<string, string> = {
  'editor.background': '--surface-1',
  'editor.foreground': '--ink',
  'editorLineNumber.foreground': '--ink-faint',
  'editorLineNumber.activeForeground': '--ink-muted',
  'editor.lineHighlightBackground': '--surface-2',
  'editor.selectionBackground': '--accent-soft',
  'editorCursor.foreground': '--accent',
  'editorWidget.background': '--surface-2',
  'editorWidget.border': '--line',
  'editorIndentGuide.background1': '--line',
  'scrollbarSlider.background': '--accent-soft',
}

/** The brand token values, in the six- or eight-digit hex form Monaco takes. Others are left to the base theme. */
function tokenColours(): Record<string, string> {
  const css = getComputedStyle(document.documentElement)
  const out: Record<string, string> = {}
  for (const [key, name] of Object.entries(COLOURS)) {
    const v = css.getPropertyValue(name).trim()
    if (/^.[0-9a-f]{6}(?:[0-9a-f]{2})?$/i.test(v) && v.startsWith(String.fromCharCode(35))) out[key] = v
  }
  return out
}

/** The editor theme, built from the current app theme's tokens so the two always match. */
export function applyTheme(): void {
  const light = document.documentElement.getAttribute('data-theme') === 'light'
  monaco.editor.defineTheme('library', { base: light ? 'vs' : 'vs-dark', inherit: true, rules: [], colors: tokenColours() })
  monaco.editor.setTheme('library')
}

export { monaco }
