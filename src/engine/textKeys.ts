// The keys that change or move about in a shape's text, on a slide and on a sheet, as the engines' commands.

import { isMac } from '../lib/platform'

export type TextKeyCommand =
  | { cmd: 'moveCaret'; to: string; extend: boolean }
  | { cmd: 'backspace' | 'deleteText'; word: boolean }
  | { cmd: 'enter' | 'lineBreak' | 'selectAllText' | 'endEdit' }
  | { cmd: 'tab'; shift: boolean }

/** What a key does in the text being edited, or null for one that isn't for that. */
export function textKey(e: Pick<KeyboardEvent, 'key' | 'shiftKey' | 'altKey' | 'metaKey' | 'ctrlKey'>): TextKeyCommand | null {
  const mod = isMac ? e.metaKey : e.ctrlKey
  const byWord = isMac ? e.altKey : e.ctrlKey
  const toEnd = isMac && e.metaKey
  const move = (to: string): TextKeyCommand => ({ cmd: 'moveCaret', to, extend: e.shiftKey })
  switch (e.key) {
    case 'ArrowLeft':
      return move(toEnd ? 'lineStart' : byWord ? 'wordLeft' : 'left')
    case 'ArrowRight':
      return move(toEnd ? 'lineEnd' : byWord ? 'wordRight' : 'right')
    case 'ArrowUp':
      return move(toEnd ? 'start' : 'up')
    case 'ArrowDown':
      return move(toEnd ? 'end' : 'down')
    case 'Home':
      return move(mod ? 'start' : 'lineStart')
    case 'End':
      return move(mod ? 'end' : 'lineEnd')
    case 'Backspace':
      return { cmd: 'backspace', word: byWord }
    case 'Delete':
      return { cmd: 'deleteText', word: byWord }
    case 'Enter':
      return { cmd: e.shiftKey ? 'lineBreak' : 'enter' }
    case 'Tab':
      return { cmd: 'tab', shift: e.shiftKey }
    case 'Escape':
      return { cmd: 'endEdit' }
    default:
      return mod && !e.altKey && e.key.toLowerCase() === 'a' ? { cmd: 'selectAllText' } : null
  }
}
