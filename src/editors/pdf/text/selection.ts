// The text selection in a PDF view: two carets (page and position in that page's reading order,
// text/model.ts), set by the pointer and the keyboard, drawn by each page's TextLayer and copied
// as plain text. The browser's own selection isn't used: the pages hold no text for it.

import type { Box } from '../engine/protocol'
import type { DocStore } from '../engine/store'
import { caretInLine, caretLine, glyphBox, hit, lineRange, paragraphRange, textOf, wordAfter, wordAt, wordBefore, type PageText } from './model'

export interface Caret {
  page: number
  pos: number
  /** At the end of the line before `pos`, not the start of the one it begins (the same position). */
  end?: boolean
}

/** What a click picks, by how many clicks: a place, a word, a line, a paragraph. */
type Unit = 'char' | 'word' | 'line' | 'paragraph'
const UNITS: Unit[] = ['char', 'word', 'line', 'paragraph']

const before = (a: Caret, b: Caret) => a.page < b.page || (a.page === b.page && a.pos < b.pos)

export interface SelectionHost {
  store: DocStore
  /** The page under (or nearest) a point on screen, and the point on it in display points. */
  locate(clientX: number, clientY: number): { index: number; x: number; y: number } | null
  /** Scroll so `box` (display points) on page `index` is in view. */
  reveal(index: number, box: Box): void
}

export class TextSelection {
  anchor: Caret | null = null
  focus: Caret | null = null
  /** Called when a drag or a click that selected text ends (the Highlight tool highlights it then). */
  onSelected: (() => void) | null = null
  private listeners = new Set<() => void>()
  /** Where Shift with Up and Down keeps the caret across lines, in display points. */
  private goal: number | null = null
  private scroller: HTMLElement | null = null
  private detach: (() => void) | null = null
  /** Bumped by every change; a key step waiting for a page's text gives up if it moved on. */
  private changes = 0
  /** A click's selection waits this long for a further click (a word becoming a line) before it counts. */
  private settle = 0

  constructor(private host: SelectionHost) {}

  subscribe = (fn: () => void) => {
    this.listeners.add(fn)
    return () => void this.listeners.delete(fn)
  }

  private emit() {
    this.changes++
    for (const fn of this.listeners) fn()
  }

  get empty() {
    return !this.anchor || !this.focus || (this.anchor.page === this.focus.page && this.anchor.pos === this.focus.pos)
  }

  /** The selection's two ends, first one first. */
  ends(): [Caret, Caret] | null {
    if (this.empty) return null
    return before(this.anchor!, this.focus!) ? [this.anchor!, this.focus!] : [this.focus!, this.anchor!]
  }

  /** The positions selected on page `index`: [start, end), with Infinity for "to its end". */
  rangeOn(index: number): [number, number] | null {
    const ends = this.ends()
    if (!ends || index < ends[0].page || index > ends[1].page) return null
    return [index === ends[0].page ? ends[0].pos : 0, index === ends[1].page ? ends[1].pos : Infinity]
  }

  set(anchor: Caret | null, focus: Caret | null = anchor) {
    this.anchor = anchor
    this.focus = focus
    this.goal = null
    this.emit()
  }

  clear() {
    if (!this.anchor && !this.focus) return
    this.set(null)
  }

  /** Every page's text. */
  selectAll() {
    const last = this.host.store.pages.length - 1
    if (last < 0) return
    this.set({ page: 0, pos: 0 }, { page: last, pos: Number.MAX_SAFE_INTEGER })
  }

  /** Each selected page with its text and the positions selected on it. */
  async pages(): Promise<{ index: number; text: PageText; start: number; end: number }[]> {
    const ends = this.ends()
    if (!ends) return []
    const out = []
    const { store } = this.host
    for (let index = ends[0].page; index <= ends[1].page; index++) {
      if (!store.pages[index]) break
      let text = store.textOf(index)
      if (!text) {
        const current = store.getText(index)
        // Let the worker read one page ahead while we put this one in reading order. The next
        // iteration still asks the store, in case OCR or a page edit invalidated the request.
        if (index < ends[1].page && store.pages[index + 1] && !store.textOf(index + 1)) {
          void store.getText(index + 1).catch(() => {})
        }
        text = await current
      }
      const [start, end] = this.rangeOn(index) ?? [0, 0]
      const s = Math.max(0, start)
      const e = Math.min(text.size, end)
      if (e > s) out.push({ index, text, start: s, end: e })
    }
    return out
  }

  /** The selected text, in reading order. */
  async text(): Promise<string> {
    return joinPages((await this.pages()).map((p) => textOf(p.text, p.start, p.end)))
  }

  /** The selected text if every page it covers has its text already, else null. */
  textNow(): string | null {
    const ends = this.ends()
    if (!ends) return ''
    const parts: string[] = []
    for (let index = ends[0].page; index <= ends[1].page; index++) {
      const text = this.host.store.textOf(index)
      if (!text) return null
      const [start, end] = this.rangeOn(index)!
      parts.push(textOf(text, start, end))
    }
    return joinPages(parts)
  }

  // ── Pointer

  /** Starts listening on the scrolling element that holds the pages. */
  attach(scroller: HTMLElement) {
    this.detach?.()
    this.scroller = scroller
    const onDown = (e: MouseEvent) => {
      const target = e.target as Element
      if (target.closest('.text-layer')) this.mouseDown(e)
      // A press anywhere else (between pages, on a link, a field or a tool) drops the selection.
      else if (e.button === 0) this.clear()
    }
    const onCopy = (e: ClipboardEvent) => {
      if (this.empty || !this.owns()) return
      e.preventDefault()
      const now = this.textNow()
      if (now !== null) e.clipboardData?.setData('text/plain', now)
      // Pages scrolled away have to be read first.
      else void this.text().then((t) => navigator.clipboard?.writeText(t))
    }
    // WebKit asks before it offers Copy: there's no selection of its own to copy.
    const onBeforeCopy = (e: Event) => {
      if (!this.empty && this.owns()) e.preventDefault()
    }
    scroller.addEventListener('mousedown', onDown)
    document.addEventListener('copy', onCopy)
    document.addEventListener('beforecopy', onBeforeCopy)
    this.detach = () => {
      scroller.removeEventListener('mousedown', onDown)
      document.removeEventListener('copy', onCopy)
      document.removeEventListener('beforecopy', onBeforeCopy)
    }
  }

  destroy() {
    window.clearTimeout(this.settle)
    this.detach?.()
    this.detach = null
    this.scroller = null
    this.listeners.clear()
  }

  /** Whether copying now copies this selection: the pages have the focus, or nothing else does, and no field does. */
  private owns() {
    const active = document.activeElement
    if (!this.scroller?.isConnected || !this.scroller.offsetParent) return false
    if (active instanceof HTMLElement && (active.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName))) return false
    return !active || active === document.body || this.scroller.contains(active)
  }

  /** The caret and glyph under a point on screen, with the page's text, if it has come. */
  private at(clientX: number, clientY: number) {
    const loc = this.host.locate(clientX, clientY)
    if (!loc) return null
    const text = this.host.store.textOf(loc.index)
    if (!text) {
      // Read it now, for the next move.
      void this.host.store.getText(loc.index).catch(() => {})
      return null
    }
    const h = hit(text, loc.x, loc.y)
    return h && { page: loc.index, text, ...h }
  }

  /** The unit (word, line…) around a point, as two carets. */
  private unitAt(at: NonNullable<ReturnType<TextSelection['at']>>, unit: Unit): [Caret, Caret] {
    const { page, text } = at
    if (unit === 'char') return [{ page, pos: at.pos, end: at.end }, { page, pos: at.pos, end: at.end }]
    const [s, e] = unit === 'word' ? wordAt(text, at.glyph) : unit === 'line' ? lineRange(text, at.glyph) : paragraphRange(text, at.glyph)
    return [
      { page, pos: s },
      { page, pos: e, end: e > s },
    ]
  }

  /** For a right-click: keeps the selection when it's on it, and otherwise picks the word there, if there's one. */
  pickAt(clientX: number, clientY: number) {
    const at = this.at(clientX, clientY)
    const range = at && this.rangeOn(at.page)
    if (at && range && at.glyph >= range[0] && at.glyph < range[1] && this.over(at, clientX, clientY)) return
    if (at && this.over(at, clientX, clientY)) this.set(...this.unitAt(at, 'word'))
    else this.clear()
  }

  /** Whether the nearest glyph to a point is under it. */
  private over(at: NonNullable<ReturnType<TextSelection['at']>>, clientX: number, clientY: number): boolean {
    const loc = this.host.locate(clientX, clientY)
    const box = glyphBox(at.text, at.glyph)
    return !!loc && !!box && loc.x >= box.x - 2 && loc.x <= box.x + box.w + 2 && loc.y >= box.y - 2 && loc.y <= box.y + box.h + 2
  }

  mouseDown(e: MouseEvent) {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.altKey) return
    e.preventDefault()
    window.clearTimeout(this.settle)
    this.scroller?.focus({ preventScroll: true })
    const start = this.at(e.clientX, e.clientY)
    if (!start) {
      if (!e.shiftKey) this.clear()
      return
    }
    const unit = UNITS[Math.min(Math.max(e.detail, 1), 4) - 1]
    // Shift-click moves the far end of the selection there.
    let fixed: [Caret, Caret]
    if (e.shiftKey && this.anchor) {
      fixed = [this.anchor, this.anchor]
      const [s, end] = this.unitAt(start, 'char')
      this.anchor = fixed[0]
      this.focus = before(s, fixed[0]) ? s : end
    } else {
      fixed = this.unitAt(start, unit)
      this.anchor = fixed[0]
      this.focus = fixed[1]
    }
    this.goal = null
    this.emit()
    const dragUnit = e.shiftKey ? 'char' : unit
    let last = { x: e.clientX, y: e.clientY }
    let moved = false
    const extend = () => {
      const now = this.at(last.x, last.y)
      if (!now) return
      const [s, end] = this.unitAt(now, dragUnit)
      // Growing backwards keeps the far end of what was first picked, and the other way round.
      if (before(s, fixed[0])) [this.anchor, this.focus] = [fixed[1], s]
      else [this.anchor, this.focus] = [fixed[0], before(end, fixed[1]) ? fixed[1] : end]
      this.emit()
    }
    // Near or past the edge of the view, the pages scroll and the selection follows.
    const scroller = this.scroller
    let frame = 0
    let moveFrame = 0
    const scroll = () => {
      frame = 0
      if (!scroller) return
      const r = scroller.getBoundingClientRect()
      const edge = 16
      const speed = (p: number, lo: number, hi: number) => (p < lo + edge ? Math.max(-40, p - lo - edge) : p > hi - edge ? Math.min(40, p - hi + edge) : 0)
      const dx = speed(last.x, r.left, r.right)
      const dy = speed(last.y, r.top, r.bottom)
      if (!dx && !dy) return
      scroller.scrollBy(dx / 2, dy / 2)
      extend()
      frame = requestAnimationFrame(scroll)
    }
    const move = (ev: MouseEvent) => {
      last = { x: ev.clientX, y: ev.clientY }
      moved ||= Math.hypot(ev.clientX - e.clientX, ev.clientY - e.clientY) > 3
      moveFrame ||= requestAnimationFrame(() => {
        moveFrame = 0
        extend()
      })
      frame ||= requestAnimationFrame(scroll)
    }
    const up = () => {
      cancelAnimationFrame(frame)
      if (moveFrame) {
        cancelAnimationFrame(moveFrame)
        moveFrame = 0
        extend()
      }
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
      window.removeEventListener('blur', up)
      if (this.empty) return
      if (moved) this.onSelected?.()
      else this.settle = window.setTimeout(() => !this.empty && this.onSelected?.(), 400)
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
    window.addEventListener('blur', up)
  }

  // ── Keyboard

  /**
   * Shift with an arrow key, Home or End moves the selection's far end (by a word with Option or
   * Ctrl, to the line's end with ⌘), onto the next or last page too; ⌘A selects every page;
   * Escape drops the selection. Returns whether it used the key.
   */
  keyDown(e: KeyboardEvent): boolean {
    const mod = e.metaKey || e.ctrlKey
    if (mod && !e.shiftKey && !e.altKey && e.key.toLowerCase() === 'a') {
      this.selectAll()
      return true
    }
    if (e.key === 'Escape' && !this.empty) {
      this.clear()
      return true
    }
    if (!e.shiftKey || !this.focus || !this.anchor) return false
    const step: Step | null =
      e.key === 'ArrowRight' ? (e.metaKey ? 'lineEnd' : e.altKey || e.ctrlKey ? 'wordNext' : 'next')
      : e.key === 'ArrowLeft' ? (e.metaKey ? 'lineStart' : e.altKey || e.ctrlKey ? 'wordPrev' : 'prev')
      : e.key === 'ArrowDown' ? 'down'
      : e.key === 'ArrowUp' ? 'up'
      : e.key === 'End' ? 'lineEnd'
      : e.key === 'Home' ? 'lineStart'
      : null
    if (!step) return false
    void this.move(step)
    return true
  }

  private async move(step: Step) {
    const store = this.host.store
    const from = this.focus!
    const changes = this.changes
    const textAt = async (index: number) => store.textOf(index) ?? (await store.getText(index).catch(() => null))
    let text = await textAt(from.page)
    if (!text || this.changes !== changes) return
    let page = from.page
    let pos = Math.min(from.pos, text.size)
    let end = !!from.end
    const goal = this.goal
    let keepGoal = false
    const caretX = () => {
      const after = (end || pos >= text!.size) && pos > 0
      const b = glyphBox(text!, after ? pos - 1 : pos)
      return b ? (after ? b.x + b.w : b.x) : 0
    }
    switch (step) {
      case 'next':
      case 'wordNext':
        if (pos < text.size) pos = step === 'next' ? pos + 1 : wordAfter(text, pos)
        else if (store.pages[page + 1]) {
          const next = await textAt(page + 1)
          if (!next) return
          page++
          text = next
          pos = step === 'next' ? Math.min(1, next.size) : wordAfter(next, 0)
        }
        break
      case 'prev':
      case 'wordPrev':
        if (pos > 0) pos = step === 'prev' ? pos - 1 : wordBefore(text, pos)
        else if (page > 0) {
          const prev = await textAt(page - 1)
          if (!prev) return
          page--
          text = prev
          pos = step === 'prev' ? Math.max(0, prev.size - 1) : wordBefore(prev, prev.size)
        }
        break
      case 'lineStart':
      case 'lineEnd': {
        if (!text.size) break
        const [s, e] = lineRange(text, text.lines[caretLine(text, pos, end)].start)
        pos = step === 'lineStart' ? s : e
        end = step === 'lineEnd'
        break
      }
      case 'down':
      case 'up': {
        const x = goal ?? (text.size ? caretX() : 0)
        keepGoal = true
        // On a page with no text, the next line is on the page after (or before) it.
        let li = !text.lines.length ? (step === 'down' ? 0 : -1) : caretLine(text, pos, end) + (step === 'down' ? 1 : -1)
        if (li < 0 || li >= text.lines.length) {
          // The next page with text on it, past any blank or picture-only ones.
          const way = step === 'down' ? 1 : -1
          let other = page + way
          let found: PageText | null = null
          for (; store.pages[other]; other += way) {
            const t = await textAt(other)
            if (this.changes !== changes) return
            if (t?.lines.length) {
              found = t
              break
            }
          }
          if (!found) {
            pos = step === 'down' ? text.size : 0
            break
          }
          page = other
          text = found
          li = step === 'down' ? 0 : found.lines.length - 1
        }
        const line = text.lines[li]
        pos = caretInLine(text, li, x, line.box.y + line.box.h / 2).pos
        end = pos === line.end
        this.goal = x
        break
      }
    }
    if (this.changes !== changes) return
    if (step !== 'lineEnd' && step !== 'up' && step !== 'down') end = false
    this.focus = { page, pos, end }
    if (!keepGoal) this.goal = null
    const keep = this.goal
    this.emit()
    this.goal = keep
    const b = glyphBox(text, Math.min(pos, text.size - 1))
    if (b) this.host.reveal(page, b)
  }
}

type Step = 'next' | 'prev' | 'wordNext' | 'wordPrev' | 'lineStart' | 'lineEnd' | 'up' | 'down'

const SENTENCE_END = /[.!?:;。！？」』"”)]$/

/** Pages' texts joined: a sentence that runs onto the next page goes on with a space, or without a broken word's hyphen. */
function joinPages(parts: string[]): string {
  let out = ''
  for (const part of parts) {
    if (!part) continue
    if (!out) {
      out = part
      continue
    }
    const tail = out.trimEnd()
    const head = part.trimStart()
    if (/\p{L}-$/u.test(tail) && /^\p{Ll}/u.test(head)) out = tail.slice(0, -1) + head
    else if (tail && !SENTENCE_END.test(tail) && /^\p{Ll}/u.test(head)) out = `${tail} ${head}`
    else out = `${tail}\n${head}`
  }
  return out
}
