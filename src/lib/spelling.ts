// Spelling for the text the web view's own spell checker never sees: Word documents and
// presentations, which Writan draws itself, and LaTeX source, where commands and math are left
// out. Words are checked by the system's checker (src-tauri/src/spelling.rs: macOS's, Windows',
// or Hunspell on Linux), in the user's language, and remembered so each is asked about once.
// On macOS and Windows, Markdown, text and other text fields use the web view's checker. Linux's
// web view has none, so there they use this one too (`ownSpelling`).

import type { MenuEntry } from '../components/ui'
import { nativeSpelling } from '../mobile/device'
import type { SpellingService } from '../plugins/api'
import { showFloatingMenu } from './floatingMenu'
import { isLinux, isTauri } from './platform'

interface Backend {
  /** The words given that are misspelled. */
  check(words: string[]): Promise<string[]>
  suggest(word: string): Promise<string[]>
  learn(word: string): Promise<void>
}

/** Test builds can stand in for the system's checker (window.__spellFake). */
function backend(): Backend | null {
  if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) {
    const fake = (window as { __spellFake?: Backend }).__spellFake
    if (fake) return fake
  }
  if (import.meta.env.VITE_MOBILE === '1') return nativeSpelling
  if (!isTauri) return null
  const invoke = async <T,>(cmd: string, args: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)
  return {
    check: (words) => invoke<string[]>('spell_check', { words }),
    suggest: (word) => invoke<string[]>('spell_suggest', { word }),
    learn: (word) => invoke<void>('spell_learn', { word }),
  }
}

export const spellingAvailable = () => !!backend()

/**
 * Whether text fields and Markdown use this checker instead of the web view's: on Linux, where
 * WebKitGTK checks nothing, so they get the Hunspell dictionaries Word documents use.
 */
export const ownSpelling = () => isLinux && import.meta.env.VITE_MOBILE !== '1' && spellingAvailable()

/** Cap on remembered dictionary lookups so long sessions stay bounded in memory. */
export const MAX_KNOWN_WORDS = 50_000

/** Bounded LRU cache mapping checked words to `true` (spelled right) or `false` (misspelled). */
export class WordCache {
  private readonly map = new Map<string, boolean>()
  private readonly capacity: number

  constructor(capacity = MAX_KNOWN_WORDS) {
    this.capacity = Math.max(1, capacity)
  }

  get size(): number {
    return this.map.size
  }

  has(word: string): boolean {
    return this.map.has(word)
  }

  get(word: string): boolean | undefined {
    const v = this.map.get(word)
    if (v === undefined) return undefined
    // Promote to most-recently-used.
    this.map.delete(word)
    this.map.set(word, v)
    return v
  }

  set(word: string, ok: boolean): void {
    if (this.map.has(word)) this.map.delete(word)
    this.map.set(word, ok)
    while (this.map.size > this.capacity) {
      const oldest = this.map.keys().next().value
      if (oldest === undefined) break
      this.map.delete(oldest)
    }
  }

  clear(): void {
    this.map.clear()
  }
}

/** Words already asked about: true when spelled right. */
const known = new WordCache(MAX_KNOWN_WORDS)
/** Words the user chose to ignore, until Writan quits. */
const ignored = new Set<string>()
/** Words the user learned in this session, protected from stale in-flight check responses. */
const learned = new Set<string>()
const listeners = new Set<(word?: string) => void>()

/** Tells documents to check again, after a word was learned or ignored. */
export function onSpellingChanged(f: (word?: string) => void) {
  listeners.add(f)
  return () => {
    listeners.delete(f)
  }
}
const changed = (word?: string) => listeners.forEach((f) => f(word))

export interface Word {
  word: string
  /** UTF-16 offsets into the text. */
  start: number
  end: number
}

const WORD = /[\p{L}\p{M}\p{N}]+(?:['’][\p{L}\p{M}]+)*/gu

/**
 * The words in `text` worth checking: not numbers or words with digits, not all-capital
 * abbreviations, not single letters, and not parts of web or email addresses or file names.
 */
export function wordsIn(text: string): Word[] {
  const out: Word[] = []
  for (const m of text.matchAll(WORD)) {
    const word = m[0]
    const start = m.index
    const end = start + word.length
    if (word.length < 2 || /\p{N}/u.test(word) || (word === word.toUpperCase() && word !== word.toLowerCase())) continue
    const before = text[start - 1] ?? ''
    const after = text[end] ?? ''
    // A dot or colon between letters (example.com, a:b) joins the parts of an address.
    const joined = (c: string | undefined) => !!c && /[\p{L}\p{N}]/u.test(c)
    if (/[@/\\_#]/.test(before) || (/[.:]/.test(before) && joined(text[start - 2]))) continue
    if (/[@/\\_]/.test(after) || (/[.:]/.test(after) && joined(text[end + 1]))) continue
    out.push({ word, start, end })
  }
  return out
}

/** Which of `words` are misspelled: asks the system about the ones not seen before. */
export async function misspelled(words: Iterable<string>): Promise<Set<string>> {
  const b = backend()
  const out = new Set<string>()
  if (!b) return out
  const unique = [...new Set(words)]
  // Keep this request's answers locally so LRU eviction or concurrent calls cannot lose them.
  const resolved = new Map<string, boolean>()
  const ask: string[] = []
  for (const w of unique) {
    if (ignored.has(w) || learned.has(w)) {
      resolved.set(w, true)
      continue
    }
    const cached = known.get(w)
    if (cached !== undefined) resolved.set(w, cached)
    else ask.push(w)
  }
  for (let i = 0; i < ask.length; i += 400) {
    const chunk = ask.slice(i, i + 400)
    try {
      const bad = new Set(await b.check(chunk))
      for (const w of chunk) {
        const ok = learned.has(w) || !bad.has(w)
        known.set(w, ok)
        resolved.set(w, ok)
      }
    } catch {
      // No checker: nothing is underlined.
      for (const w of chunk) {
        known.set(w, true)
        resolved.set(w, true)
      }
    }
  }
  for (const [w, ok] of resolved) {
    if (!ok && !ignored.has(w) && !learned.has(w)) out.add(w)
  }
  return out
}

/**
 * The right-click menu's entries for a misspelled word: up to six corrections, then Ignore
 * Spelling and Learn Spelling. `replace` puts a correction in the word's place.
 */
export async function spellingMenu(word: string, replace: (with_: string) => void): Promise<MenuEntry[]> {
  const b = backend()
  if (!b) return []
  const guesses = (await b.suggest(word).catch(() => [] as string[])).slice(0, 6)
  const items: MenuEntry[] = guesses.length
    ? guesses.map((g) => ({ label: g, onSelect: () => replace(g) }))
    : [{ label: 'No Guesses Found', disabled: true, onSelect: () => {} }]
  items.push(
    {
      label: 'Ignore Spelling',
      separatorBefore: true,
      onSelect: () => {
        ignored.add(word)
        changed(word)
      },
    },
    {
      label: 'Learn Spelling',
      onSelect: () => {
        learned.add(word)
        known.set(word, true)
        changed(word)
        void b.learn(word).catch(() => {})
      },
    },
  )
  return items
}

/** The misspelled words in `text`, with UTF-16 offsets into it. */
export async function misspelledIn(text: string): Promise<{ from: number; to: number; word: string }[]> {
  const words = wordsIn(text)
  if (!words.length) return []
  const bad = await misspelled(words.map((w) => w.word))
  return words.filter((w) => bad.has(w.word)).map((w) => ({ from: w.start, to: w.end, word: w.word }))
}

/** This checker for CodeMirror and plugins, with the menu drawn by components/FloatingMenu.tsx. */
export const spellingService: SpellingService = {
  check: misspelledIn,
  menu(word, x, y, replace) {
    void spellingMenu(word, replace).then((items) => items.length && showFloatingMenu({ x, y, items }))
  },
  onChanged: (listener) => onSpellingChanged(() => listener()),
}
