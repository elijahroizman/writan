// Saving an exported PDF where the user picks, then showing it in a tab.

import * as platform from './platform'
import { useWorkspace } from '../state/workspace'

/** Asks where to save a PDF, starting beside the file at `near`. Null when cancelled. */
export async function pickPdfPath(name: string, near: string | null): Promise<string | null> {
  const path = await platform.pickSavePath(name, 'pdf', near)
  if (!path || path.toLowerCase().endsWith('.pdf')) return path
  // A name typed with another file type's extension (the document's own, say) mustn't be written over.
  return platform.confirmReplace(`${path}.pdf`)
}

export async function writeAndOpenPdf(path: string, pdf: Uint8Array): Promise<void> {
  const ws = useWorkspace.getState()
  const open = ws.tabs.find((t) => t.path === path)
  if (open?.dirty) throw new Error(`“${open.title}” is open with unsaved changes. Save or close it first, or export under another name.`)
  await platform.writeFile(path, pdf)
  // Exported over a PDF that's open: show what was just written.
  if (open) await ws.revert(open.id)
  await ws.openPaths([path])
}
