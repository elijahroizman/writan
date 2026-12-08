// Guard for automatic editor focus on mount, tab activation, or async document load.
// Stops loading editors from stealing focus away from open modals or focused panels.

const MODALS = '[aria-modal="true"], .modal-backdrop'
const OVERLAYS = '[role="dialog"], [role="alertdialog"], [role="menu"]'

/** A modal the user can see. One left open inside a background tab's inert view doesn't count. */
function isShownModal(el: Element): boolean {
  if (el.closest('[inert]')) return false
  if (!el.getClientRects().length) return false
  return getComputedStyle(el).visibility !== 'hidden'
}

/** Whether a visible modal dialog is currently open. */
export function hasOpenModal(): boolean {
  if (typeof document === 'undefined') return false
  for (const el of document.querySelectorAll(MODALS)) {
    if (isShownModal(el)) return true
  }
  return false
}

/**
 * Whether an editor may automatically take keyboard focus right now.
 * Returns false while a visible modal is open, or while focus is inside a visible
 * non-modal panel (such as Share, Updates, or Theme Editor) or an open menu.
 */
export function canAutoFocusEditor(): boolean {
  if (typeof document === 'undefined' || hasOpenModal()) return false
  const active = document.activeElement
  if (active instanceof Element) {
    const overlay = active.closest(OVERLAYS)
    if (overlay && !overlay.closest('[inert]')) return false
  }
  return true
}
