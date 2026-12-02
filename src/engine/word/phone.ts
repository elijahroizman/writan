// Typing on a phone. A phone's keyboard corrects words, suggests the next one and capitalises a
// new sentence from the text it sees around the caret, and it makes those changes itself, in the
// text field. So on a phone the page view's hidden text field holds the caret's paragraph (after
// the paragraph before it and a line break), with its caret where the document's is. The keyboard
// edits that text as it would any text; each change is worked out from what the field held
// before and after and made in the document. The desktop keeps an empty field and its keys.
//
// While something is selected the field holds a single space instead, so typing replaces the
// selection and a backspace deletes it.

import type { CaretContext, WordEngine } from './engine'

/** How much of the paragraph before the caret's goes in the field: enough for the keyboard to
 * tell a sentence is starting. */
const BEFORE = 400

/** What the field holds: `value`, its caret, and where its text is in the document. */
interface Held {
  value: string
  caret: number
  /** The text before the caret's paragraph (the paragraph before it and a line break) is the
   * first `head` units; null when the field holds a selection's stand-in. */
  at: { path: number[]; head: number; prev: { path: number[]; from: number } | null } | null
}

/**
 * The edit that turned `old` into `now`: units `from` to `to` of `old` replaced by `text`. The
 * carets settle which of several equal characters changed: the edit starts no later than either
 * caret, and what's inserted ends at the new one.
 */
export function textChange(old: string, now: string, oldCaret: number, newCaret: number): { from: number; to: number; text: string } | null {
  if (old === now) return null
  let start = 0
  const startMax = Math.min(old.length, now.length, oldCaret, newCaret)
  while (start < startMax && old.charCodeAt(start) === now.charCodeAt(start)) start++
  let end = 0
  const endMax = Math.min(old.length - start, now.length - Math.max(start, newCaret))
  while (end < endMax && old.charCodeAt(old.length - 1 - end) === now.charCodeAt(now.length - 1 - end)) end++
  // Never between the halves of a surrogate pair (an emoji).
  if (start > 0 && isLow(old.charCodeAt(start))) start--
  if (end > 0 && isLow(old.charCodeAt(old.length - end))) end--
  return { from: start, to: old.length - end, text: now.slice(start, now.length - end) }
}

const isLow = (c: number) => c >= 0xdc00 && c <= 0xdfff

export class TextMirror {
  private held: Held | null = null
  constructor(
    private engine: WordEngine,
    private input: () => HTMLTextAreaElement | null,
    private run: (cmd: Record<string, unknown> & { cmd: string }) => unknown,
  ) {}

  /** The field's caret is at its very start: a backspace there has nothing of its own to delete. */
  atStart() {
    const input = this.input()
    return !!input && input.selectionStart === 0 && input.selectionEnd === 0
  }

  /** Brings the field up to date with the document, touching it only where it differs: setting
   * its text or caret tells the keyboard to start over, losing the word it was correcting. */
  sync() {
    const input = this.input()
    if (!input) return
    const ctx: CaretContext | null = this.engine.state.image ? null : this.engine.caretContext()
    let held: Held
    if (ctx) {
      const before = ctx.prev ? ctx.prev.text.slice(-BEFORE) : null
      const head = before === null ? 0 : before.length + 1
      held = {
        value: before === null ? ctx.text : `${before}\n${ctx.text}`,
        caret: head + ctx.offset,
        at: { path: ctx.path, head, prev: ctx.prev && before !== null ? { path: ctx.prev.path, from: ctx.prev.text.length - before.length } : null },
      }
    } else {
      const selected = this.engine.state.hasSelection
      held = { value: selected ? ' ' : '', caret: selected ? 1 : 0, at: null }
    }
    this.held = held
    if (input.value !== held.value) input.value = held.value
    if (document.activeElement === input && (input.selectionStart !== held.caret || input.selectionEnd !== held.caret)) input.setSelectionRange(held.caret, held.caret)
  }

  /** Where unit `o` of the field is in the document: [path, offset]. */
  private place(o: number): [number[], number] {
    const at = this.held!.at!
    if (o >= at.head) return [at.path, o - at.head]
    const prev = at.prev!
    return [prev.path, prev.from + Math.min(o, at.head - 1)]
  }

  /**
   * Makes the change the keyboard just made to the field in the document. `composing` while an
   * input method's composition is open: the field is left alone then, so as not to end it.
   */
  apply(composing: boolean) {
    const input = this.input()
    const held = this.held
    if (!input || !held) return
    const now = input.value
    const caret = input.selectionEnd ?? now.length
    const change = textChange(held.value, now, held.caret, caret)
    if (change) {
      const { from, to, text } = change
      if (!held.at) {
        // A selection's stand-in: anything typed replaces the selection; deleting deletes it.
        if (text) this.run({ cmd: 'insertText', text })
        else this.run({ cmd: 'backspace', word: false })
      } else if (from === to && from === held.caret) {
        // Typed at the caret: the document's own typing, which undo takes back a word at a time.
        if (text) this.run({ cmd: 'insertText', text })
      } else if (!text && to === held.caret && to - from === 1) {
        // One character before the caret, or the line break between paragraphs: a backspace,
        // which also takes a list's bullet off before joining paragraphs, as Word does.
        this.run({ cmd: 'backspace', word: false })
      } else {
        // A word corrected, a suggestion taken, a word deleted: select what changed and replace it.
        this.run({ cmd: 'select', anchor: this.place(from), focus: this.place(to) })
        if (text) this.run({ cmd: 'insertText', text })
        else this.run({ cmd: 'backspace', word: false })
      }
    }
    if (composing) {
      // The composition's text is in the document as it goes; the field stays as the input
      // method has it until the composition ends.
      this.held = { ...held, value: now, caret }
    } else this.sync()
  }
}

/** Text a Cut or Copy in the phone's edit menu put on the clipboard, with the document's own
 * formatting, so pasting it back in keeps that formatting. */
let copied: { text: string; json: string } | null = null

export function rememberCopy(text: string, json: string) {
  copied = { text, json }
}

/** The formatting for text on the clipboard, if it's what was last copied from a document. */
export function copiedJson(text: string) {
  return copied && copied.text === text ? copied.json : null
}

/** The word around `offset` in `text` (UTF-16 units). */
export function wordAround(text: string, offset: number): [number, number] {
  const word = /[\p{L}\p{N}_'’]/u
  let a = offset
  let b = offset
  while (a > 0 && word.test(text[a - 1])) a--
  while (b < text.length && word.test(text[b])) b++
  return [a, b]
}
