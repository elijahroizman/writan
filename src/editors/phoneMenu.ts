import type { MenuEntry } from '../components/ui'
import { isMobile } from '../lib/platform'

// Short words iOS leaves lowercase inside a Title Case label ("Hide in Slideshow").
const MINOR = new Set(['a', 'an', 'and', 'as', 'at', 'by', 'for', 'in', 'of', 'on', 'or', 'the', 'to', 'with'])

/** A menu label in Title Case, as iOS menus have them: "Delete slide" → "Delete Slide". */
export function titleCase(label: string): string {
  const words = label.split(' ')
  return words.map((word, i) => (i > 0 && i < words.length - 1 && MINOR.has(word) ? word : word.charAt(0).toUpperCase() + word.slice(1))).join(' ')
}

/**
 * An editor's popover menu as a phone shows it: labels in Title Case and no keyboard shortcuts.
 * The computer keeps its sentence case and shortcuts.
 */
export function phoneMenu(items: MenuEntry[]): MenuEntry[] {
  if (!isMobile) return items
  return items.map((item) => ({ ...item, label: titleCase(item.label), shortcut: undefined }))
}
