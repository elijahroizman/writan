// Export as PDF for pictures opened together: one PDF with a page for each, in the order the
// group's sidebar shows them, with the edits made to each (saved or not). The PDF is saved where
// the user picks and opens in a tab.

import * as platform from './platform'
import { pickPdfPath, writeAndOpenPdf } from './savePdf'
import { copyKeptOut, isKeptOut } from '../state/keptOut'
import { groupMembers, saveNear, useWorkspace } from '../state/workspace'

export async function exportImageSet(group: string): Promise<boolean> {
  const members = groupMembers(useWorkspace.getState().tabs, group)
  if (!members.length) return false
  try {
    const path = await pickPdfPath(members[0].title, saveNear(members[0]))
    if (!path) return false
    const [{ readTabBytes }, { exportImagesToPdf }] = await Promise.all([import('./convert'), import('./pdf/exporter')])
    const images = []
    for (const tab of members) {
      // The file's name tells a picture's format when its first bytes don't.
      const name = tab.path ? platform.basename(tab.path) : tab.title
      images.push({ bytes: await readTabBytes(tab), nameOrMime: name })
    }
    copyKeptOut({ tab: members.find(isKeptOut)?.id }, { file: path })
    await writeAndOpenPdf(path, await exportImagesToPdf(images))
    return true
  } catch (err) {
    await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t export the images')
    return false
  }
}
