// On a phone, Find sits in the breadcrumb's place, and the pill (or the keyboard) covers the bottom
// of the screen. Each editor scrolls its current match into its own view, which runs under both.
// This moves the match into the part of the screen that shows: below Find and above the pill.

/** Where the current match is drawn: PDF marks it, Word and Excel select it, Markdown's page selects its text. */
function currentMatch(view: Element): { el: Element; rect: DOMRect } | null {
  const seen = (r: DOMRect) => r.width > 0 || r.height > 0
  for (const selector of ['.search-hit.current', '.wp-sel', '.sg-cur']) {
    const els = [...view.querySelectorAll(selector)].filter((e) => seen(e.getBoundingClientRect()))
    if (!els.length) continue
    // A match over two lines is two boxes: from the first's top to the last's bottom.
    const first = els[0].getBoundingClientRect()
    const bottom = Math.max(...els.map((e) => e.getBoundingClientRect().bottom))
    return { el: els[0], rect: new DOMRect(first.left, first.top, first.width, bottom - first.top) }
  }
  const sel = window.getSelection()
  if (sel?.rangeCount) {
    const range = sel.getRangeAt(0)
    const node = range.startContainer
    const el = node instanceof Element ? node : node.parentElement
    const rect = range.getBoundingClientRect()
    if (el && view.contains(el) && !el.closest('.find-bar') && seen(rect)) return { el, rect }
  }
  return null
}

/** The nearest box around `el` that scrolls up and down. */
function scrollerOf(el: Element): HTMLElement | null {
  for (let e = el.parentElement; e; e = e.parentElement) {
    const y = getComputedStyle(e).overflowY
    if ((y === 'auto' || y === 'scroll') && e.scrollHeight > e.clientHeight) return e
  }
  return null
}

/** How much of the screen's bottom the keyboard covers (MobileShell.tsx, useKeyboardInset). */
const keyboard = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--m-keyboard')) || 0

/** What iOS keeps clear for the home indicator (--m-home-inset, an env() that only a box can resolve). */
function homeInset(): number {
  const probe = document.createElement('div')
  probe.style.cssText = 'position:fixed;visibility:hidden;pointer-events:none;height:var(--m-home-inset)'
  document.body.append(probe)
  const height = probe.getBoundingClientRect().height
  probe.remove()
  return height
}

function reveal(bar: HTMLElement) {
  const view = bar.closest('.view') ?? document.querySelector('.m-views .view[data-active="true"]')
  const match = view && currentMatch(view)
  if (!match) return
  // Below Find, and below Excel's column letters, which stay at the top of its grid.
  let top = bar.getBoundingClientRect().bottom
  const heads = view.querySelector('.sg-colheads')?.getBoundingClientRect()
  if (heads && heads.bottom > top && heads.top < innerHeight / 2) top = heads.bottom
  top += 12
  // Above the keyboard, the home indicator, and the pill when it's at the bottom.
  let bottom = innerHeight - Math.max(keyboard(), homeInset())
  const pill = document.querySelector('.m-pill')?.getBoundingClientRect()
  if (pill && pill.height && pill.top > innerHeight / 2) bottom = Math.min(bottom, pill.top)
  bottom -= 12
  const { rect } = match
  let dy = 0
  if (rect.top < top) dy = rect.top - top
  else if (rect.bottom > bottom) dy = Math.min(rect.bottom - bottom, rect.top - top)
  if (Math.abs(dy) >= 1) scrollerOf(match.el)?.scrollBy({ top: dy })
}

/**
 * Moves Find's current match into sight, once the editor has scrolled to it and drawn it, and again
 * a moment later for an editor that lays out late (a large document, PDF's pages). Returns a
 * cleanup that cancels both.
 */
export function revealFindMatch(bar: HTMLElement | null): () => void {
  if (!bar) return () => {}
  let frame = requestAnimationFrame(() => {
    frame = requestAnimationFrame(() => reveal(bar))
  })
  const timer = window.setTimeout(() => reveal(bar), 400)
  return () => {
    cancelAnimationFrame(frame)
    clearTimeout(timer)
  }
}
