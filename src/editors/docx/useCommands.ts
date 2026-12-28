import type { WordEngine } from '../../engine/word/engine'
import { useDocxEditor } from '../../engine/word/react'
import { showError } from '../../lib/platform'

/**
 * Runs something once the code it needs is here: the commands few documents use load with the first use. Not when the
 * selection has moved meanwhile, as it was meant for the table or text that was selected. `failed` says what didn't work.
 */
export async function withCommands(editor: WordEngine | null, failed: string, then: (editor: WordEngine) => void) {
  if (!editor) return
  const at = editor.doc.selection()
  try {
    await editor.loadCommands()
  } catch {
    return showError('Check your internet connection and try again.', failed)
  }
  if (!editor.disposed && editor.doc.selection() === at) then(editor)
}

export function useCommands(failed: string) {
  const editor = useDocxEditor()
  return (then: () => void) => withCommands(editor, failed, then)
}

/** Changes sections, columns, which headers there are or the watermark (`LayoutDraft` in crates/office-word). */
export function changeLayout(editor: WordEngine | null, draft: { change: string; [key: string]: unknown }) {
  void withCommands(editor, 'Writan couldn’t change the page layout', (editor) => {
    editor.runAndReveal({ cmd: 'layout', draft })
    editor.focus()
  })
}
