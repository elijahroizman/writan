// Spell checking for CodeMirror with Writan's checker (`SpellingService`): misspelled words in
// the visible text get a red wavy line a moment after typing stops, and right-clicking one
// offers corrections. The word being typed waits until the caret leaves it. LaTeX uses it, and
// on Linux so do Markdown and text, since WebKitGTK checks nothing.

import type { EditorState, Extension } from '@codemirror/state'
import { Prec, RangeSetBuilder, StateEffect, StateField } from '@codemirror/state'
import type { DecorationSet, ViewUpdate } from '@codemirror/view'
import { Decoration, EditorView, ViewPlugin } from '@codemirror/view'

export interface SpellingService {
  /** The misspelled words in `text`, with UTF-16 offsets into it. */
  check(text: string): Promise<{ from: number; to: number; word: string }[]>
  /** Shows corrections, Ignore Spelling and Learn Spelling at a point in the window. */
  menu(word: string, x: number, y: number, replace: (correction: string) => void): void
  /** Calls `listener` after a word is learned or ignored. Returns a function that stops it. */
  onChanged(listener: () => void): () => void
}

/**
 * The text from `from` to `to` with everything that isn't prose (code, commands, math) turned
 * into spaces, so offsets still match the document.
 */
export type ProseMask = (state: EditorState, from: number, to: number) => string

/** How long after typing stops the visible text is checked again. */
const DELAY = 350

const setMarks = StateEffect.define<DecorationSet>()
const misspelledMark = Decoration.mark({ class: 'cm-misspelled' })

const marks = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    for (const e of tr.effects) if (e.is(setMarks)) return e.value
    return tr.docChanged ? value.map(tr.changes) : value
  },
  provide: (f) => EditorView.decorations.from(f),
})

const SQUIGGLE =
  "url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='6' height='3'%3E%3Cpath d='M0 2.5 1.5 .5 3 2.5 4.5 .5 6 2.5' fill='none' stroke='%23e5484d' stroke-width='1'/%3E%3C/svg%3E\") repeat-x left bottom / 6px 3px"

const theme = EditorView.baseTheme({ '.cm-misspelled': { background: SQUIGGLE } })

export function spellcheck(service: SpellingService, mask?: ProseMask): Extension {
  const checker = ViewPlugin.fromClass(
    class {
      timer = 0
      stopped = false
      /** The last change was typing, so a misspelled word ending at the caret is still being typed. */
      typing = false
      /** A misspelled word left alone because it was being typed. */
      held = false
      stopChanges: () => void

      constructor(readonly view: EditorView) {
        this.stopChanges = service.onChanged(() => this.schedule(0))
        this.schedule(0)
      }

      update(u: ViewUpdate) {
        if (u.docChanged) {
          this.typing = u.transactions.some((tr) => tr.isUserEvent('input.type'))
          this.schedule(DELAY)
        } else if (u.viewportChanged) {
          this.schedule(100)
        } else if (u.selectionSet && this.typing) {
          this.typing = false
          if (this.held) this.schedule(0)
        }
      }

      schedule(delay: number) {
        window.clearTimeout(this.timer)
        this.timer = window.setTimeout(() => void this.check(), delay)
      }

      async check() {
        const { view } = this
        const state = view.state
        const { from, to } = view.viewport
        const text = mask ? mask(state, from, to) : state.doc.sliceString(from, to)
        const found = await service.check(text).catch(() => [])
        // A change since then has scheduled another check.
        if (this.stopped || view.state.doc !== state.doc) return
        const head = view.state.selection.main
        const b = new RangeSetBuilder<Decoration>()
        this.held = false
        for (const w of found) {
          if (this.typing && head.empty && head.head === from + w.to) {
            this.held = true
            continue
          }
          b.add(from + w.from, from + w.to, misspelledMark)
        }
        view.dispatch({ effects: setMarks.of(b.finish()) })
      }

      destroy() {
        this.stopped = true
        window.clearTimeout(this.timer)
        this.stopChanges()
      }
    },
  )

  const menu = EditorView.domEventHandlers({
    contextmenu(e, view) {
      if (!(e.target instanceof Element) || !e.target.closest('.cm-misspelled')) return false
      const pos = view.posAtCoords({ x: e.clientX, y: e.clientY })
      if (pos == null) return false
      let hit: { from: number; to: number } | null = null
      view.state.field(marks).between(pos, pos, (from, to) => {
        hit = { from, to }
        return false
      })
      if (!hit) return false
      const { from, to } = hit
      e.preventDefault()
      const word = view.state.sliceDoc(from, to)
      // The word is selected, as other apps do, so the correction replaces it.
      view.dispatch({ selection: { anchor: from, head: to } })
      service.menu(word, e.clientX, e.clientY, (correction) => {
        if (view.state.sliceDoc(from, to) !== word) return
        view.dispatch({ changes: { from, to, insert: correction }, selection: { anchor: from + correction.length }, userEvent: 'input.spelling' })
        view.focus()
      })
      return true
    },
  })

  // The web view's own checker would underline the same words, and commands and code too.
  return [marks, checker, menu, theme, Prec.highest(EditorView.contentAttributes.of({ spellcheck: 'false' }))]
}
