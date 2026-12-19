// After someone has saved three different documents, Writan asks once for a star on GitHub. In
// the app, Star on GitHub stars it with the GitHub account this computer is signed in to (the
// GitHub CLI's login or a GH_TOKEN variable, see src-tauri/src/github_star.rs). Without one, or
// in a browser, it opens the repository page.

import { showDialog, useDialogs } from './dialogs'
import { hasOpenModal } from './editorFocus'
import { isTauri, openExternal, showMessage } from './platform'

const KEY = 'writan.starPrompt'
const REPO_URL = 'https://github.com/elijahroizman/writan'
const SAVES_BEFORE_ASKING = 3
/** The question waits for this long without typing, clicking, pointer movement or scrolling. */
const IDLE_MS = 3000
const ACTIVITY = ['keydown', 'pointerdown', 'pointermove', 'wheel'] as const

interface Stored {
  /** The documents saved so far, until there are enough to ask. */
  saved?: string[]
  asked?: boolean
}

const invoke = async <T>(cmd: string) => (await import('@tauri-apps/api/core')).invoke<T>(cmd)

let asking = false

/** Counts a saved document by its path, and asks for a star once three different ones are saved. */
export function recordSave(path: string): void {
  if (asking) return
  try {
    const stored = JSON.parse(localStorage.getItem(KEY) || '{}') as Stored
    if (stored.asked) return
    const saved = Array.isArray(stored.saved) ? stored.saved.filter((p) => typeof p === 'string') : []
    if (!saved.includes(path) && saved.length < SAVES_BEFORE_ASKING) {
      saved.push(path)
      localStorage.setItem(KEY, JSON.stringify({ saved } satisfies Stored))
    }
    if (saved.length < SAVES_BEFORE_ASKING) return
  } catch {
    return
  }
  asking = true
  void ask().finally(() => (asking = false))
}

/** Asked once, whatever the answer. Storage that can't remember that never asks. */
function markAsked(): boolean {
  try {
    localStorage.setItem(KEY, JSON.stringify({ asked: true } satisfies Stored))
    return true
  } catch {
    return false
  }
}

async function ask(): Promise<void> {
  // Someone who has already starred it isn't asked.
  if (isTauri && (await invoke<boolean | null>('github_starred').catch(() => null)) === true) {
    markAsked()
    return
  }
  // Quitting before the question shows leaves it for the next save.
  await whenIdle()
  if (!markAsked()) return
  const answer = await showDialog({
    kind: 'info',
    title: 'Enjoying Writan?',
    message: 'Star it on GitHub to help other people find it.',
    buttons: [
      // Not the star button: a Space or Enter meant for the document mustn't star it.
      { label: 'Not Now', value: 'no', focus: true },
      { label: 'Star on GitHub', value: 'star', primary: true },
    ],
    cancelValue: 'no',
  })
  if (answer !== 'star') return
  if (isTauri && (await invoke<boolean>('github_star').catch(() => false))) {
    await showMessage('Your GitHub account now stars Writan.', 'Thanks for the star')
    return
  }
  await openExternal(REPO_URL)
}

/** Resolves once no dialog is open and nobody has typed, clicked, moved the pointer or scrolled for IDLE_MS. */
function whenIdle(): Promise<void> {
  return new Promise((resolve) => {
    let timer = 0
    const restart = () => {
      window.clearTimeout(timer)
      timer = window.setTimeout(() => {
        if (useDialogs.getState().queue.length || hasOpenModal()) return restart()
        for (const type of ACTIVITY) window.removeEventListener(type, restart, true)
        stopWatchingDialogs()
        resolve()
      }, IDLE_MS)
    }
    for (const type of ACTIVITY) window.addEventListener(type, restart, { capture: true, passive: true })
    // The app's dialogs keep their keys (Escape included) from these listeners.
    const stopWatchingDialogs = useDialogs.subscribe(restart)
    restart()
  })
}
