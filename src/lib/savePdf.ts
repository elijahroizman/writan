// Saving an exported PDF where the user picks, then showing it in a tab.

import * as platform from './platform'
import { useWorkspace } from '../state/workspace'

/** Asks where to save a PDF, starting beside the file at `near`. Null when cancelled. */
export async function pickPdfPath(name: string, near: string | null): Promise<string | null> {
  const path = await platform.pickSavePath(name, 'pdf', near)
  if (!path || path.toLowerCase().endsWith('.pdf')) return path
  // A name typed with another file type's extension (the document's own, say) mustn't be written over.
  const pdf = `${path}.pdf`
  if (await platform.pathExists(pdf)) {
    const ok = await platform.confirmDialog(`“${platform.basename(pdf)}” already exists. Exporting replaces it.`, { title: 'Replace file?', okLabel: 'Replace', danger: true })
    if (!ok) return null
  }
  return pdf
}

export async function writeAndOpenPdf(path: string, pdf: Uint8Array): Promise<void> {
  await platform.writeFile(path, pdf)
  const ws = useWorkspace.getState()
  // Exported over a PDF that's open: show what was just written.
  const open = ws.tabs.find((t) => t.path === path)
  if (open && !open.dirty) await ws.revert(open.id)
  await ws.openPaths([path])
}
