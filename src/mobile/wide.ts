import { useSyncExternalStore } from 'react'

// A wide window: an iPad, or an unfolded iPhone Duo. There the editors put slides, the Markdown
// preview and comments beside the document instead of under or over it. The same width as the
// `min-width: 690px` rules in mobile.css.
const query = typeof matchMedia === 'undefined' ? null : matchMedia('(min-width: 690px)')

const subscribe = (change: () => void) => {
  query?.addEventListener('change', change)
  return () => query?.removeEventListener('change', change)
}
const matches = () => !!query?.matches

export function useWide() {
  return useSyncExternalStore(subscribe, matches)
}
