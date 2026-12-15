// Spelling in a text field (an Excel cell, a PDF form field) where the web view has no checker
// of its own (Linux, see `ownSpelling`): a copy of the field's text laid over it, invisible but
// for a red wavy line under each misspelled word, and corrections on right-click.

import { useEffect, useRef } from 'react'
import type { RefObject } from 'react'
import { misspelledIn, onSpellingChanged, ownSpelling, spellingMenu } from './spelling'
import { showFloatingMenu } from './floatingMenu'

type Field = HTMLInputElement | HTMLTextAreaElement

/** How long after typing stops the field is checked again. */
const DELAY = 350

/** The styles the copy takes from the field, so its words fall where the field's do. */
const COPIED = [
  'boxSizing', 'width', 'height', 'paddingTop', 'paddingRight', 'paddingBottom', 'paddingLeft',
  'borderTopWidth', 'borderRightWidth', 'borderBottomWidth', 'borderLeftWidth', 'borderTopStyle', 'borderRightStyle', 'borderBottomStyle', 'borderLeftStyle',
  'fontFamily', 'fontSize', 'fontWeight', 'fontStyle', 'fontStretch', 'fontVariant', 'letterSpacing', 'wordSpacing', 'lineHeight',
  'textAlign', 'textIndent', 'textTransform', 'direction', 'tabSize', 'transform', 'transformOrigin', 'whiteSpace', 'overflowWrap', 'wordBreak', 'zIndex',
] as const

/**
 * Underlines misspelled words in `field` until `stop` is called. Call `changed` when its text is
 * set other than by typing.
 */
export function watchFieldSpelling(field: Field, enabled: () => boolean = () => true): { stop(): void; changed(): void } {
  const copy = document.createElement('div')
  copy.className = 'field-spelling'
  copy.setAttribute('aria-hidden', 'true')
  const multiline = field instanceof HTMLTextAreaElement
  const element: HTMLElement = field
  let timer = 0
  let stopped = false
  let words: { from: number; to: number; word: string }[] = []
  let checked = field.value

  const place = () => {
    const parent = field.parentElement
    if (!parent) return
    // The field can move without changing size, when the box it's placed in does.
    if (field.offsetParent !== watched) {
      if (watched) resized.unobserve(watched)
      watched = field.offsetParent
      if (watched) resized.observe(watched)
    }
    if (copy.parentElement !== parent) field.after(copy)
    const s = getComputedStyle(field)
    for (const k of COPIED) copy.style[k] = s[k]
    copy.style.borderColor = 'transparent'
    copy.style.left = `${field.offsetLeft}px`
    copy.style.top = `${field.offsetTop}px`
    // The field's box, less any scroll bar, which narrows where its lines wrap.
    const px = (v: string) => parseFloat(v) || 0
    const bar = field.offsetWidth - field.clientWidth - px(s.borderLeftWidth) - px(s.borderRightWidth)
    copy.style.boxSizing = 'border-box'
    copy.style.width = `${field.offsetWidth - bar}px`
    copy.style.height = `${field.offsetHeight}px`
    if (!multiline) {
      // An input centers its one line and never wraps it.
      copy.style.whiteSpace = 'pre'
      copy.style.lineHeight = `${field.clientHeight - px(s.paddingTop) - px(s.paddingBottom)}px`
    }
    copy.scrollTop = field.scrollTop
    copy.scrollLeft = field.scrollLeft
  }

  const draw = () => {
    const text = field.value
    const line = document.createElement('span')
    line.className = 'field-spelling-line'
    let at = 0
    for (const w of words) {
      line.append(text.slice(at, w.from))
      const mark = document.createElement('span')
      mark.className = 'field-squiggle'
      mark.textContent = text.slice(w.from, w.to)
      line.append(mark)
      at = w.to
    }
    // A trailing line break needs something after it to take up its line.
    line.append(text.slice(at) + (multiline ? '\u200b' : ''))
    copy.replaceChildren(line)
    place()
  }

  const check = async () => {
    const text = field.value
    if (stopped) return
    if (!enabled() || !text.trim()) {
      words = []
      checked = text
      copy.remove()
      return
    }
    const found = await misspelledIn(text)
    if (stopped || field.value !== text) return
    // The word being typed waits until the caret leaves it.
    const caret = document.activeElement === field && field.selectionStart === field.selectionEnd ? field.selectionEnd : -1
    words = found.filter((w) => w.to !== caret || text === checked)
    checked = text
    if (words.length) draw()
    else copy.remove()
  }

  const schedule = (delay = DELAY) => {
    window.clearTimeout(timer)
    timer = window.setTimeout(() => void check(), delay)
  }

  const onInput = () => {
    // Words move as the text changes: hide the old lines until the new ones are found.
    copy.remove()
    schedule()
  }
  const onScroll = () => {
    copy.scrollTop = field.scrollTop
    copy.scrollLeft = field.scrollLeft
  }
  const onContextMenu = (e: MouseEvent) => {
    if (!copy.isConnected || field.value !== checked) return
    const marks = [...copy.querySelectorAll<HTMLElement>('.field-squiggle')]
    const i = marks.findIndex((m) => [...m.getClientRects()].some((r) => e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom))
    const hit = words[i]
    if (!hit) return
    e.preventDefault()
    e.stopPropagation()
    const before = field.value
    field.focus()
    field.setSelectionRange(hit.from, hit.to)
    void spellingMenu(hit.word, (correction) => {
      if (stopped || field.value !== before) return
      const value = before.slice(0, hit.from) + correction + before.slice(hit.to)
      // Through the native setter, so React's onChange sees the change.
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(field), 'value')?.set?.call(field, value)
      field.dispatchEvent(new Event('input', { bubbles: true }))
      field.focus()
      field.setSelectionRange(hit.from + correction.length, hit.from + correction.length)
    }).then((items) => !stopped && items.length && showFloatingMenu({ x: e.clientX, y: e.clientY, items }))
  }
  const onCaret = () => {
    // The caret left a word that was being typed, or the text was set without typing.
    if (field.value === checked) schedule(0)
    else onInput()
  }

  // A field that changes size moves its words.
  const resized = new ResizeObserver(() => copy.isConnected && place())
  let watched: Element | null = null
  resized.observe(field)
  field.addEventListener('input', onInput)
  field.addEventListener('scroll', onScroll)
  element.addEventListener('contextmenu', onContextMenu, true)
  field.addEventListener('blur', onCaret)
  field.addEventListener('keyup', onCaret)
  field.addEventListener('mouseup', onCaret)
  const stopChanges = onSpellingChanged(() => schedule(0))
  schedule(0)
  const stop = () => {
    stopped = true
    window.clearTimeout(timer)
    stopChanges()
    resized.disconnect()
    copy.remove()
    field.removeEventListener('input', onInput)
    field.removeEventListener('scroll', onScroll)
    element.removeEventListener('contextmenu', onContextMenu, true)
    field.removeEventListener('blur', onCaret)
    field.removeEventListener('keyup', onCaret)
    field.removeEventListener('mouseup', onCaret)
  }
  return { stop, changed: onInput }
}

/**
 * Spelling for a text field. Where the web view checks spelling the field just asks it to
 * (`spellCheck` on the element); on Linux this hook draws the underlines. Returns the value for
 * the field's `spellCheck`. `enabled` is read on each check (false for a formula, say). Pass a
 * controlled field's `value`, so text set without typing is checked too.
 */
export function useFieldSpelling(ref: RefObject<Field | null>, enabled: () => boolean = () => true, value?: string): boolean {
  const own = ownSpelling()
  const watch = useRef<ReturnType<typeof watchFieldSpelling> | null>(null)
  useEffect(() => {
    const field = ref.current
    if (!own || !field) return
    const w = watchFieldSpelling(field, enabled)
    watch.current = w
    return () => {
      watch.current = null
      w.stop()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [own])
  useEffect(() => {
    // Typing already told it; this catches text set from outside, like another cell selected.
    watch.current?.changed()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value])
  return !own
}
