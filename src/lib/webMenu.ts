// The web view's own right-click menu has Back, Refresh and Print, and Refresh reloads the whole
// app. It's kept where it's the only way to cut, copy and paste, look a word up or fix its spelling:
// in text fields, and on selected text. Writan's own menus answer their clicks before this runs.

/** Inputs that hold text; the web view's menu on the others (a checkbox, a slider) has nothing for them. */
const TEXT_INPUTS = new Set(['text', 'search', 'url', 'tel', 'email', 'password', 'number'])

function editsText(target: Element): boolean {
  // The engines' hidden input isn't a field anyone sees.
  if (target.closest('[data-engine-input]')) return false
  const field = target.closest('input, textarea')
  if (field instanceof HTMLInputElement) return TEXT_INPUTS.has(field.type)
  return !!field || (target instanceof HTMLElement && target.isContentEditable)
}

/** On the selection itself: an empty part of a panel that holds selected text isn't. */
function onSelectedText(x: number, y: number): boolean {
  const selection = window.getSelection()
  if (!selection || selection.isCollapsed || !selection.rangeCount || !selection.toString().trim()) return false
  // Nor is what's selected in the engines' hidden input, which goes past what shows of it.
  const at = selection.anchorNode
  if ((at instanceof Element ? at : at?.parentElement)?.closest('[data-engine-input]')) return false
  return [...selection.getRangeAt(0).getClientRects()].some((r) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom)
}

/** Whether a right-click has been answered already, or is one that the web view's own menu is for. */
export function menuTaken(e: Pick<MouseEvent, 'defaultPrevented' | 'target' | 'clientX' | 'clientY'>): boolean {
  return e.defaultPrevented || (e.target instanceof Element && editsText(e.target)) || onSelectedText(e.clientX, e.clientY)
}

/** Turns the web view's menu off everywhere else. */
export function stopWebMenu() {
  window.addEventListener('contextmenu', (e) => {
    if (!menuTaken(e)) e.preventDefault()
  })
}
