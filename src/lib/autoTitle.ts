// Names a new document after what's in it, if that's turned on in Settings › AI agents, so its tab says
// what it is and Save suggests that. A small network finds the phrase that names it
// (crates/office-convert-wasm/src/name.rs), here in the conversion worker, so the text stays on this
// computer. Only a document made in Writan that has no file yet and that nobody named, and nothing says
// so when no phrase will do.
//
// It gets a name early, and another once there's a page to go by. Slides and sheets say what they are in
// fewer words.

import { useAi } from '../state/ai'
import { canUseProviders } from '../state/provider'
import { canRename, changingPassword, getEditor, notBack, onEdited, useWorkspace, type DocTab } from '../state/workspace'
import { KINDS } from './kinds'
import nameModelUrl from './nameModel.bin?url'

/** How many words a document has when it gets its name, and when it gets a better one. */
const WORDS = [60, 250]
const FEW_WORDS = [25, 100]
/** Asked after this long without an edit, so a sentence isn't cut in the middle. */
const PAUSE = 3000
/** The most times one document is read for a name, with the ones that brought none. */
const MOST = 4

interface Naming {
  timer: number
  /** The name it got here. Another since is the person's. */
  given: string | null
  /** Asked again once it has this many words. */
  next: number
  asked: number
  asking: boolean
}
const namings = new Map<string, Naming>()

/** The untitled name a new document has, such as “Untitled Document 2”. */
const isUntitled = (tab: DocTab) => {
  const { untitled, create } = KINDS[tab.kind]
  return !!create && tab.title.startsWith(untitled) && /^( \d+)?$/.test(tab.title.slice(untitled.length))
}

/** The tab, if it's still for this to name. */
function open(id: string): DocTab | null {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === id)
  // Nor one that's getting a password, before it's saved with it.
  const ours = tab && tab.password === undefined && !changingPassword.has(id) && !tab.path && !tab.near && canRename(tab) && !notBack(tab) && (isUntitled(tab) || tab.title === namings.get(id)?.given)
  return ours && useAi.getState().naming ? tab : null
}

/** Words, or in a script without spaces, every two letters. A number by itself says nothing. */
export function countWords(text: string): number {
  const dense = text.match(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}]/gu)?.length ?? 0
  return dense / 2 + (text.match(/[^\s|]*\p{L}[^\s|]*/gu)?.filter((w) => !/^[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Thai}]/u.test(w)).length ?? 0)
}

/** A phrase from a document as a name a file can have, or null when it can't be one. */
export function titleFrom(phrase: string): string | null {
  const title = phrase
    .replace(/^[#*_"'“”‘’«»\s]+|[*_"'“”‘’«»\s]+$/g, '')
    .replace(/\s*:\s+/g, ' - ')
    .replace(/[\\/:*?"<>|\p{Cc}]+/gu, ' ')
    .replace(/\s+/g, ' ')
    .replace(/[.\s]+$/, '')
    .trim()
  return title && title.length <= 80 ? title : null
}

/** A name for a document with this text (Markdown), or null when nothing in it clearly is one. */
export async function nameFor(text: string): Promise<string | null> {
  const response = await fetch(nameModelUrl)
  if (!response.ok) return null
  const { nameOffThread } = await import('./convertClient')
  return titleFrom((await nameOffThread(text, new Uint8Array(await response.arrayBuffer()))) ?? '')
}

/** The marks that LaTeX writes before a letter, as Unicode has them after it. */
const ACCENTS: Record<string, string> = { '"': '\u0308', "'": '\u0301', '`': '\u0300', '^': '\u0302', '~': '\u0303', c: '\u0327', v: '\u030c' }

/** LaTeX as Markdown, as far as a name needs: its title and sections as headings, and the text without commands. */
export function latexText(source: string): string {
  // More than the network reads, and little enough that no source holds up the page.
  const text = source
    .slice(0, 20_000)
    .replace(/(^|[^\\])%.*$/gm, '$1')
    .replace(/\\(["'`^~])\s*(?:\{\\?([a-zA-Z])\}|([a-zA-Z]))|\\([cv])(?:\{([a-zA-Z])\}|\s+([a-zA-Z]))/g, (_, mark, a, b, hook, c, d) => `${a ?? b ?? c ?? d}${ACCENTS[mark ?? hook]}`.normalize('NFC'))
    .replace(/\\ss(?![a-zA-Z])\s*/g, 'ß')
  // What's in the braces, with one more pair in it, as in \title{On \emph{Cargo} Bikes}. A short title can come before them.
  const TITLE = /\\title\s*(?:\[[^\]]*\])?\s*\{((?:[^{}]|\{[^{}]*\})*)\}/
  // Those whose braces hold no text.
  const COMMANDS = /\\(?:begin|end|label|ref|cite|thanks|includegraphics|usepackage|documentclass)\*?(?:\[[^\]]*\])?\{[^{}]*\}/g
  const plain = (s: string) => s.replace(/\\([%&$#_])/g, '$1').replace(/\\\\(?:\[[^\]]*\])?|\\[a-zA-Z]+\*?/g, ' ').replace(/[{}]/g, '').replace(/[ \t]+/g, ' ')
  const title = plain((TITLE.exec(text)?.[1] ?? '').replace(COMMANDS, '')).replace(/\s+/g, ' ').trim()
  const body = text
    .slice(Math.max(0, text.indexOf('\\begin{document}')))
    .replace(COMMANDS, '')
    .replace(TITLE, '')
    .replace(/\\(?:sub)*section\*?\s*(?:\[[^\]]*\])?\s*\{([^{}]*)\}/g, '\n\n## $1\n\n')
  return `${title && `# ${title}\n\n`}${plain(body)}`
}

async function textOf(tab: DocTab): Promise<string> {
  const editor = getEditor(tab.id)!
  // As crash recovery takes it, so nothing that's being typed is ended for this.
  const bytes = await (editor.committedBytes?.() ?? editor.getBytes())
  if (tab.kind === 'latex') return latexText(new TextDecoder().decode(bytes))
  if (tab.kind === 'txt' || tab.kind === 'md') return new TextDecoder().decode(bytes)
  const { markdownOffThread } = await import('./convertClient')
  const text = await markdownOffThread(bytes, `document.${KINDS[tab.kind].extensions[0]}`)
  // Pictures come as text too.
  return text.replace(/!\[[^\]]*\]\([^)]*\)/g, '')
}

function later(id: string, wait = PAUSE) {
  const naming = namings.get(id)
  if (!naming) return
  window.clearTimeout(naming.timer)
  naming.timer = window.setTimeout(() => void name(id, naming).catch(() => {}), wait)
}

async function name(id: string, naming: Naming) {
  const tab = open(id)
  const editor = getEditor(id)
  if (!tab) return
  if (naming.asking) return later(id)
  if (naming.asked >= MOST) return
  if (!editor || (editor.busy?.() && !editor.committedBytes)) return later(id)
  naming.asking = true
  try {
    const began = performance.now()
    const text = await textOf(tab)
    // A document that's slow to read, as one full of pictures, is read less often.
    slow.set(id, (performance.now() - began) * 50)
    const words = countWords(text)
    if (words < naming.next || !open(id)) return
    naming.asked++
    const [, second] = wordsFor(tab)
    naming.next = Math.max(words * 2, second)
    const title = await nameFor(text)
    const now = open(id)
    if (title && now) {
      // The second name is the last.
      if (naming.given || words >= second) naming.asked = MOST
      naming.given = title
      if (now.title !== title) useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === id ? { ...t, title } : t)) }))
    }
  } finally {
    naming.asking = false
  }
}

const slow = new Map<string, number>()
const wordsFor = (tab: DocTab) => (tab.kind === 'pptx' || tab.kind === 'xlsx' ? FEW_WORDS : WORDS)

function edited(id: string) {
  const tab = open(id)
  if (!tab) return
  let naming = namings.get(id)
  if (!naming) namings.set(id, (naming = { timer: 0, given: null, next: wordsFor(tab)[0], asked: 0, asking: false }))
  if (naming.asked < MOST) later(id, Math.max(PAUSE, slow.get(id) ?? 0))
}

/** Names documents from now on. Returns what stops it. */
export function startNaming(): () => void {
  if (!canUseProviders()) return () => {}
  const stopEdits = onEdited(edited)
  const stopTabs = useWorkspace.subscribe((now, before) => {
    if (now.tabs === before.tabs) return
    for (const [id, naming] of namings) {
      if (now.tabs.some((t) => t.id === id)) continue
      window.clearTimeout(naming.timer)
      namings.delete(id)
      slow.delete(id)
    }
  })
  return () => {
    stopEdits()
    stopTabs()
    for (const { timer } of namings.values()) window.clearTimeout(timer)
    namings.clear()
  }
}
