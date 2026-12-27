import { useDocxEditor } from '../../engine/word/react'
import { showError } from '../../lib/platform'

/**
 * Runs something once the code it needs is here: the commands few documents use load with the first use. Not when the
 * selection has moved meanwhile, as it was meant for the table or text that was selected. `failed` says what didn't work.
 */
export function useCommands(failed: string) {
  const editor = useDocxEditor()
  return async (then: () => void) => {
    if (!editor) return
    const at = editor.doc.selection()
    try {
      await editor.loadCommands()
    } catch {
      return showError('Check your internet connection and try again.', failed)
    }
    if (!editor.disposed && editor.doc.selection() === at) then()
  }
}
