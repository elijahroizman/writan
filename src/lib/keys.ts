// Keyboard shortcuts are TanStack Hotkeys strings: "Mod+Shift+D", where Mod is ⌘ on a Mac and
// Ctrl elsewhere. Hotkeys reads key presses and formats labels; this file fixes the platform and
// Writan's label style for both.

import type { HotkeyPlatform } from '@tanstack/react-hotkeys'
import { formatForDisplay } from '@tanstack/react-hotkeys'
import { isMac, isWindows } from './platform'

export const KEY_PLATFORM: HotkeyPlatform = isMac ? 'mac' : isWindows ? 'windows' : 'linux'

// Writan's names for the keys Hotkeys shows as symbols everywhere: ↩ on a Mac, words elsewhere.
const MAC_KEYS: Record<string, string> = { Enter: '↩', Space: 'Space' }
const OTHER_KEYS: Record<string, string> = {
  Enter: 'Enter',
  Space: 'Space',
  Backspace: 'Backspace',
  Delete: 'Delete',
  Tab: 'Tab',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  '+': 'Plus',
}
const OPTIONS = isMac ? { platform: KEY_PLATFORM, separatorToken: '', keyLabels: MAC_KEYS } : { platform: KEY_PLATFORM, keyLabels: OTHER_KEYS }

/**
 * A shortcut as this platform writes it: "⇧⌘D" on a Mac, "Ctrl+Shift+D" elsewhere. Takes a hotkey
 * string, or a chord object for something that isn't a key, such as `{ key: 'Click', mod: true }`.
 */
export function keyLabel(hotkey: string | { key: string; mod?: boolean; shift?: boolean; alt?: boolean }): string {
  return hotkey ? formatForDisplay(hotkey as Parameters<typeof formatForDisplay>[0], OPTIONS) : ''
}

/** The label's separate keycaps: ⇧, ⌘, D on a Mac; Ctrl, Shift, D elsewhere. */
export function keyCaps(hotkey: string): string[] {
  return formatForDisplay(hotkey as Parameters<typeof formatForDisplay>[0], { ...OPTIONS, parts: true }) as string[]
}
