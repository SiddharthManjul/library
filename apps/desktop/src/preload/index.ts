import { contextBridge, ipcRenderer } from 'electron'
import { checkInvoke, isNodeEvent, isWindowAction, isWorkspaceAction, type LibraryBridge } from '../shared/bridge'

// This startup hint only narrows the bridge. Main independently checks the current node.
const programming = process.argv.includes('--library-programming-workspace') && !process.argv.includes('--library-preview-shell')

// The renderer gets exactly this object: no ipcRenderer, no Node, no tokens.
const bridge: LibraryBridge = {
  invoke(method, params) {
    const checked = checkInvoke(method, params, programming)
    if (!checked.ok) return Promise.reject(new Error(`Blocked: ${checked.reason}.`))
    return ipcRenderer.invoke('library:invoke', checked.method, checked.params)
  },
  onNodeStatus(cb) {
    const listener = (_e: unknown, status: string) => cb(status)
    ipcRenderer.on('library:node-status', listener)
    return () => ipcRenderer.removeListener('library:node-status', listener)
  },
  onNodeEvent(cb) {
    const listener = (_e: unknown, name: unknown, params: unknown) => {
      if (isNodeEvent(name, programming)) cb(name, params)
    }
    ipcRenderer.on('library:node-event', listener)
    return () => ipcRenderer.removeListener('library:node-event', listener)
  },
  workspace(action) {
    if (!programming) return Promise.reject(new Error('Blocked: programming workspace disabled.'))
    if (!isWorkspaceAction(action)) return Promise.reject(new Error('Blocked: unknown workspace action.'))
    return ipcRenderer.invoke('library:workspace', action)
  },
  windowControl(action) {
    if (!isWindowAction(action)) return Promise.reject(new Error('Blocked: unknown window action.'))
    return ipcRenderer.invoke('library:window', action)
  },
  platform: process.platform,
  previewShell: process.argv.includes('--library-preview-shell'),
}

contextBridge.exposeInMainWorld('library', bridge)
