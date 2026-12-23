// Keeps the keyboard in the open dialog, for every `Modal` (components/ui.tsx): Tab goes around its
// controls, and closing it puts the focus back on what opened it.

import { useEffect, useState, type RefObject } from 'react'
import { focusActiveEditorIfIdle, isShown } from './editorFocus'

const STOPS = 'a[href], button, input, select, textarea, summary, [contenteditable="true"], [tabindex]'

const layer = (el: Element) => Number(getComputedStyle(el).zIndex) || 0

/** Whether `b` comes after `a` in the page, or is inside it. */
const follows = (a: Element, b: Element) => !!(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING)

/** The dialog in front, when several are open. */
function topModal(): Element | undefined {
  const shown = [...document.querySelectorAll('.modal-backdrop')].filter(isShown)
  return shown.reduce<Element | undefined>((top, el) => (top && layer(top) > layer(el) ? top : el), undefined)
}

/** What Tab stops at in `root`, in order. */
function stopsIn(root: Element): HTMLElement[] {
  const all = [...root.querySelectorAll<HTMLElement>(STOPS)].filter((el) => el.tabIndex >= 0 && !el.matches(':disabled') && isShown(el))
  // A group of radio buttons is one stop: the chosen one.
  const radio = (el: Element): el is HTMLInputElement => el instanceof HTMLInputElement && el.type === 'radio'
  return all.filter((el) => !radio(el) || el.checked || !all.some((o) => radio(o) && o.checked && o.name === el.name))
}

/** Moves the focus from wherever it is to the next stop in the dialog, or the one before. */
function tabWithin(modal: Element, back: boolean) {
  // A panel over the dialog (the theme editor, over Settings) is part of the round.
  const panels = [...document.querySelectorAll('[role="dialog"]:not([aria-modal])')].filter((el) => !modal.contains(el) && isShown(el) && layer(el) > layer(modal))
  const stops = [modal, ...panels].sort((a, b) => (follows(a, b) ? -1 : 1)).flatMap(stopsIn)
  const from = document.activeElement ?? document.body
  const to = back ? (stops.findLast((el) => follows(el, from)) ?? stops.at(-1)) : (stops.find((el) => follows(from, el)) ?? stops[0])
  to?.focus()
  // As the browser's own Tab does.
  if (to instanceof HTMLInputElement) to.select()
}

export function useModalFocus(modal: RefObject<HTMLElement | null>) {
  // Read as it first renders: a field with autoFocus has the focus before any effect runs.
  const [opener] = useState(() => {
    const el = document.activeElement
    return el instanceof HTMLElement && el !== document.body ? { el, direct: el.matches(':focus-visible') && !el.isContentEditable } : null
  })
  useEffect(() => {
    // After the dialog's own effects: when none of them takes the focus, the dialog does, or typing
    // would still reach the document behind it.
    queueMicrotask(() => {
      if (!modal.current || topModal() !== modal.current) return
      const panel = modal.current.firstElementChild
      if (panel instanceof HTMLElement && !modal.current.contains(document.activeElement)) {
        if (!panel.hasAttribute('tabindex')) panel.tabIndex = -1
        panel.focus({ preventScroll: true })
      }
      // WebKit types where the text cursor is, whatever has the focus.
      const selection = getSelection()
      if (selection?.anchorNode && !modal.current.contains(selection.anchorNode)) selection.removeAllRanges()
    })
    const onKey = (e: KeyboardEvent) => {
      // A menu, or a sheet in a version's preview, has its own use for Tab.
      if (e.key !== 'Tab' || e.defaultPrevented || e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return
      if (!modal.current || topModal() !== modal.current) return
      e.preventDefault()
      tabWithin(modal.current, e.shiftKey)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [modal])
  useEffect(
    () => () => {
      const idle = () => !document.activeElement || document.activeElement === document.body
      const restore = () => {
        if (!opener || !idle()) return
        const top = topModal()
        if (!top || top.contains(opener.el)) opener.el.focus({ preventScroll: true })
      }
      // The document first for a button clicked with the mouse, and for its own text: only the editor
      // knows where the cursor was.
      if (opener?.direct) restore()
      focusActiveEditorIfIdle()
      restore()
    },
    [opener],
  )
}
