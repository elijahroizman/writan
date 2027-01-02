// Guard for automatic editor focus on mount, tab activation, or async document load.
// Stops loading editors from stealing focus away from open modals or focused panels.

import { useDialogs } from './dialogs'

const MODALS = '[aria-modal="true"], .modal-backdrop'
const OVERLAYS = '[role="dialog"], [role="alertdialog"], [role="menu"]'

let activeFocus: (() => void) | null = null

/** Whether the user can see it. A modal left open inside a background tab's inert view doesn't count. */
export function isShown(el: Element): boolean {
  if (el.closest('[inert]')) return false
  if (!el.getClientRects().length) return false
  return getComputedStyle(el).visibility !== 'hidden'
}

/** Whether a visible modal dialog is currently open, one of the system's included. */
export function hasOpenModal(): boolean {
  if (typeof document === 'undefined') return false
  if (useDialogs.getState().queue.length) return true
  for (const el of document.querySelectorAll(MODALS)) {
    if (isShown(el)) return true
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

/** Blurs focus inside a non-modal overlay after an explicit tab switch so the new editor can focus. */
export function blurNonModalOverlay(): void {
  if (typeof document === 'undefined' || hasOpenModal()) return
  const active = document.activeElement
  if (active instanceof HTMLElement && active.closest(OVERLAYS)) active.blur()
}

/** Registers the active editor's focus callback while its tab is active. */
export function registerActiveEditorFocus(fn: () => void): () => void {
  activeFocus = fn
  return () => {
    if (activeFocus === fn) activeFocus = null
  }
}

/**
 * Hands focus back to the currently active editor when a modal closes (modalFocus.ts) and nothing
 * else holds focus.
 */
export function focusActiveEditorIfIdle(): void {
  if (typeof document === 'undefined') return
  const active = document.activeElement
  if (active && active !== document.body && active !== document.documentElement) return
  if (!canAutoFocusEditor()) return
  activeFocus?.()
}
