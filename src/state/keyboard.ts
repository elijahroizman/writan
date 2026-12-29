// The one keydown listener for shortcuts, in the app and in the web build: ⌘1–⌘9, app shortcuts
// (in the app on a Mac, the menu bar runs the ones it has items for), and editor shortcuts (see
// state/shortcuts.ts, which Settings can change). It listens in the capture phase, so an editor that
// swallows keys can't eat Save or Close Tab. TanStack Hotkeys matches the keys (`pressed` in state/shortcuts.ts),
// and it never matches a key an input method is composing.

import { NOT_IN_MENU, engineRuns, keysFor, mayBeShortcut, movedBuiltIn, playsWhileTyping, pressed, pressedShortcut, scopeOf, shortcutFor } from './shortcuts'
import { parseHotkey } from '@tanstack/react-hotkeys'
import { KEY_PLATFORM } from '../lib/keys'
import { getEditor, useWorkspace } from './workspace'

export interface ShortcutListener {
  /** The tab shortcuts act on. */
  tabId: () => string | null
  /** Runs an app shortcut. False when it means nothing here, and the key goes on to the page. */
  runApp: (id: string) => boolean
  /** A dialog that has the keyboard to itself is open: no shortcut runs. */
  paused?: () => boolean
  /** The command palette is open. It answers its own keys; only its shortcut still runs, to close it. */
  paletteOpen?: () => boolean
  /** ⌘1–⌘9 go to the tab in that place (0 to 8). */
  goToTab?: (index: number) => void
  /** The Mac menu bar runs app shortcuts, except those in NOT_IN_MENU. */
  menuOwnsApp?: boolean
}

const TAB_KEYS = Array.from({ length: 9 }, (_, i) => `Mod+${i + 1}`)

/** Starts listening; returns the function that stops. */
export function listenForShortcuts(o: ShortcutListener): () => void {
  const onKey = (e: KeyboardEvent) => {
    if (!mayBeShortcut(e) || o.paused?.()) return
    if (o.paletteOpen?.() && !pressedShortcut(e, 'command-palette')) return
    if (o.goToTab) {
      const index = TAB_KEYS.findIndex((keys) => pressed(e, keys))
      if (index >= 0) {
        e.preventDefault()
        o.goToTab(index)
        return
      }
    }
    const tabId = o.tabId()
    const kind = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.kind
    const scope = scopeOf(kind)
    const def = shortcutFor(e, scope)
    const stop = () => {
      e.preventDefault()
      e.stopPropagation()
    }
    if (def?.scope === 'app') {
      if (o.menuOwnsApp && !NOT_IN_MENU.has(def.id) && !controlWithoutCommand(keysFor(def.id))) {
        // The Mac menu runs it. If an engine has its own use for these keys (⌘K, a link in Word), keep them from it.
        if (movedBuiltIn(e, scope)) e.stopPropagation()
        return
      }
      if (o.runApp(def.id)) stop()
      return
    }
    // Editor shortcuts are for the document, not a field beside it (speaker notes, a comment box).
    // A function key types nothing there, so it still starts the slideshow.
    const playKey = !!def?.startsShow && /^F\d{1,2}$/.test(e.key)
    if (!playKey && e.target instanceof HTMLElement && e.target.closest('input, textarea, select') && !e.target.closest('[data-engine-input]')) return
    // A built-in shortcut still on its engine's keys: the engine does it.
    if (def && !engineRuns(def)) {
      const editor = tabId ? getEditor(tabId) : undefined
      if (def.objectKeys && !(def.startsShow && playsWhileTyping(e)) && editor?.objectKeysOff?.()) return stop()
      const action = editor?.actions?.[def.id]
      if (action && action() !== false) stop()
      return
    }
    // An engine shortcut moved to other keys: its old ones do nothing now.
    if (!def && movedBuiltIn(e, scope)) stop()
  }
  window.addEventListener('keydown', onKey, true)
  return () => window.removeEventListener('keydown', onKey, true)
}

/**
 * Keys with ⌃ but no ⌘ (Find and replace's ⌃H on a Mac). One that got this far went to the page,
 * not the menu, and would delete a character: Writan runs it.
 */
function controlWithoutCommand(keys: string): boolean {
  const p = parseHotkey(keys, KEY_PLATFORM)
  return p.ctrl && !p.meta
}
