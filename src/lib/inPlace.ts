import { webKit } from '../engine/host'

/**
 * Does something to a hidden field, such as giving it the keyboard, and leaves what's on screen where it is. WebKit
 * scrolls to an editable element's caret even when asked not to (`preventScroll`).
 */
export function inPlace(field: HTMLElement, change: () => void) {
  const were: [Element, number, number][] = []
  if (webKit) for (let el = field.parentElement; el; el = el.parentElement) were.push([el, el.scrollLeft, el.scrollTop])
  change()
  for (const [el, left, top] of were) {
    if (el.scrollLeft !== left) el.scrollLeft = left
    if (el.scrollTop !== top) el.scrollTop = top
  }
}

/** Gives a hidden field the keyboard without scrolling to it. */
export const focusInPlace = (field: HTMLElement) => inPlace(field, () => field.focus({ preventScroll: true }))
