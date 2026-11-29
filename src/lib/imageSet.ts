// Export as PDF for pictures opened together: one PDF with a page for each, in the order the
// group's sidebar shows them, with the edits made to each (saved or not). The PDF is saved where
// the user picks and opens in a tab.

import * as platform from './platform'
import { groupMembers, useWorkspace } from '../state/workspace'

export async function exportImageSet(group: string): Promise<boolean> {
  const members = groupMembers(useWorkspace.getState().tabs, group)
  if (!members.length) return false
  try {
    let path = await platform.pickSavePath(members[0].title, 'pdf')
    if (!path) return false
    // A name typed with another file type's extension (one of the pictures, say) mustn't be written over.
    if (!path.toLowerCase().endsWith('.pdf')) {
      path = `${path}.pdf`
      if (await platform.pathExists(path)) {
        const ok = await platform.confirmDialog(`“${platform.basename(path)}” already exists. Exporting replaces it.`, { title: 'Replace file?', okLabel: 'Replace', danger: true })
        if (!ok) return false
      }
    }
    const [{ readTabBytes }, { exportImagesToPdf }] = await Promise.all([import('./convert'), import('./pdf/exporter')])
    const images = []
    for (const tab of members) {
      // The file's name tells a picture's format when its first bytes don't.
      const name = tab.path ? platform.basename(tab.path) : tab.title
      images.push({ bytes: await readTabBytes(tab), nameOrMime: name })
    }
    const pdf = await exportImagesToPdf(images)
    await platform.writeFile(path, pdf)
    const ws = useWorkspace.getState()
    // Exported over a PDF that's open: show what was just written.
    const open = ws.tabs.find((t) => t.path === path)
    if (open && !open.dirty) await ws.revert(open.id)
    await ws.openPaths([path])
    return true
  } catch (err) {
    await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t export the images')
    return false
  }
}
