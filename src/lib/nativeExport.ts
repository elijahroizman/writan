// Settings and unsaved work for Writan's native app, which replaces this one through the updater.
// It has no web view, so it can't read localStorage or IndexedDB. This writes them to plain files
// in the app's data folder (src-tauri/src/native_export.rs), which its first start reads.

import { getEditor, useWorkspace } from '../state/workspace'
import { KINDS } from './kinds'
import { isTauri } from './platform'

/** Every one of Writan's localStorage items. */
export function storedItems(storage: Pick<Storage, 'length' | 'key' | 'getItem'> = localStorage): Record<string, string> {
  const items: Record<string, string> = {}
  for (let i = 0; i < storage.length; i++) {
    const key = storage.key(i)
    const value = key === null ? null : storage.getItem(key)
    if (key?.startsWith('workspace.') && value !== null) items[key] = value
  }
  return items
}

/**
 * Writes the settings out, and with `documents`, each open document with unsaved changes, as
 * recovery would reopen it. Never throws: an export that fails mustn't stop a quit or an update.
 */
export async function exportForNative(documents: boolean): Promise<void> {
  if (!isTauri) return
  try {
    const docs: { title: string; ext: string; bytes: number[] }[] = []
    if (documents) {
      for (const tab of useWorkspace.getState().tabs.filter((t) => t.dirty)) {
        const editor = getEditor(tab.id)
        const bytes = editor ? await editor.getBytes() : null
        const ext = KINDS[tab.kind]?.extensions[0]
        if (bytes && ext) docs.push({ title: tab.title, ext, bytes: Array.from(bytes) })
      }
    }
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('export_for_native', { items: storedItems(), docs })
  } catch (err) {
    console.warn('Export for the native app', err)
  }
}
