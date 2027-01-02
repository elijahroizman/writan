// The system's own menus (src-tauri/src/popup.rs). `PopoverMenu` (components/ui.tsx) shows every menu
// with one where it can: in the app, for a menu of names. Elsewhere, such as in a browser, it draws its own.

import type { MenuEntry } from '../components/ui'
import { focusInPlace } from './inPlace'
import { toAccelerator } from '../state/shortcuts'
import { clipboardText, isTauri } from './platform'

declare global {
  interface Window {
    /** Called by the app with the place of what was picked in the menu that's open. */
    __menuPicked?: (at: number) => void
  }
}

/**
 * Opens `items` at a place in the page, and waits until the menu is gone. `onPick` runs in the app's
 * call, which web views take for a click, so what it does can copy. False when the system has no menu to show.
 */
export async function popUpMenu(items: readonly MenuEntry[], at: { x: number; y: number }, onPick: (item: MenuEntry) => void): Promise<boolean> {
  if (!isTauri) return false
  const { invoke } = await import('@tauri-apps/api/core')
  window.__menuPicked = (i) => onPick(items[i])
  try {
    const answer = await invoke<{ shown: boolean } | null>('popup_menu', {
      ...at,
      items: items.map((item) => ({
        label: item.label,
        keys: item.shortcut ? toAccelerator(item.shortcut) : undefined,
        disabled: !!item.disabled,
        checked: item.checked,
        separator: !!item.separatorBefore,
        heading: item.heading,
      })),
    })
    return !!answer?.shown
  } catch (err) {
    console.warn('System menu', err)
    return false
  }
}

/**
 * Paste, for a menu: in the focused field or document, with everything a paste from the keyboard
 * has. A browser only gives a page the text, which goes to `insert`, empty if there's none.
 */
export async function pasteHere(insert: (text: string) => void): Promise<void> {
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core')
    if (await invoke<boolean | null>('paste_here')) return
  }
  insert(await clipboardText())
}

/** Copy or Cut, for a menu: the editor's hidden field gets the event that the keys would send it. */
export function copyFrom(field: HTMLElement, how: 'copy' | 'cut'): void {
  focusInPlace(field)
  // The web view copies only with something selected in the field.
  if (!(field instanceof HTMLTextAreaElement || field instanceof HTMLInputElement)) {
    window.getSelection()?.selectAllChildren(field)
    document.execCommand(how)
    return
  }
  field.value = ' '
  field.select()
  document.execCommand(how)
  field.value = ''
}
