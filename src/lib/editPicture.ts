// Editing a document's picture in the Images editor. The picture opens in a tab of its own that
// has no file: saving that tab (⌘S, or Save when it closes) puts the edited picture back into the
// document as one change, which the document's undo takes back whole. The picture is never
// written anywhere else.

import { useWorkspace } from '../state/workspace'
import { rasterDimensions, sniffPicture } from './images/formats'
import { showError } from './platform'

export interface DocumentPicture {
  /** Which picture this is, to the document: its media id. */
  key: string
  bytes: Uint8Array
  /** Its name in the document, for its format when the bytes don't say (a metafile). */
  name: string
  /** Where it is, when its key alone can't say (the same picture twice in a Markdown file), kept up to date by the document. */
  at?: { pos: number }
}

/**
 * Puts `bytes` in place of the document's picture `key`. `reshape` is the new height over width
 * when the picture's shape changed (cropped or turned). Returns the picture's key from now on, or
 * null when the document no longer has it.
 */
export type ReplacePicture = (key: string, bytes: Uint8Array, type: 'image/png' | 'image/jpeg', reshape?: number) => string | null

/** Each open picture tab: its document's tab, and every key its picture has had there. */
const open = new Map<string, { owner: string; at?: { pos: number }; versions: { key: string; shape: number | null }[] }>()

/** Opens `picture` from the document in tab `owner` in the Images editor. */
export async function editPicture(owner: string, picture: DocumentPicture, replace: ReplacePicture): Promise<void> {
  const ws = useWorkspace.getState()
  for (const id of open.keys()) if (!ws.tabs.some((t) => t.id === id)) open.delete(id)
  for (const [id, entry] of open) {
    // With a place to confirm it (Markdown), any key it had, since undo in the document can bring
    // back an older one. Without, only its newest: a copy pasted from before the edit has an older key too.
    const same = picture.at
      ? entry.at?.pos === picture.at.pos && entry.versions.some((v) => v.key === picture.key)
      : !entry.at && entry.versions[entry.versions.length - 1].key === picture.key
    if (entry.owner === owner && same) return ws.activate(id)
  }

  // The Images editor writes PNG and JPEG; anything else opens as one of those.
  let bytes = picture.bytes
  let format = sniffPicture(bytes)
  if (format !== 'png' && format !== 'jpeg') {
    try {
      const { toPngOrJpeg } = await import('./images/decode')
      bytes = (await toPngOrJpeg(bytes, picture.name)).bytes
      format = sniffPicture(bytes)
    } catch {
      await showError('Writan can’t read its format.', 'Couldn’t open the picture')
      return
    }
  }
  const ownerTitle = useWorkspace.getState().tabs.find((t) => t.id === owner)?.title
  if (!ownerTitle) return

  // Newest last. Undo in the document can bring back an older one, so saving looks for each in turn.
  const versions = [{ key: picture.key, shape: aspect(bytes) }]
  const id = useWorkspace.getState().openPicture(owner, bytes, `Picture in ${ownerTitle}.${format === 'jpeg' ? 'jpg' : 'png'}`, (edited) => {
    const type = sniffPicture(edited) === 'jpeg' ? 'image/jpeg' : 'image/png'
    const shape = aspect(edited)
    for (let i = versions.length - 1; i >= 0; i--) {
      const was = versions[i]
      const now = replace(was.key, edited, type, shape && was.shape && shape !== was.shape ? shape : undefined)
      if (now !== null) {
        versions.push({ key: now, shape })
        return true
      }
    }
    return false
  })
  open.set(id, { owner, at: picture.at, versions })
}

/** Height over width, or null when the bytes don't say. */
function aspect(bytes: Uint8Array): number | null {
  const size = rasterDimensions(bytes)
  return size && size.width > 0 && size.height > 0 ? size.height / size.width : null
}
