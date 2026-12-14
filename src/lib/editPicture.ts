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
}

/**
 * Puts `bytes` in place of the document's picture `key`. `reshape` is the new height over width
 * when the picture's shape changed (cropped or turned). Returns the picture's key from now on, or
 * null when the document no longer has it.
 */
export type ReplacePicture = (key: string, bytes: Uint8Array, type: 'image/png' | 'image/jpeg', reshape?: number) => string | null

/** Open picture tabs by document tab and picture key, so a second open shows the same tab. */
const open = new Map<string, string>()

/** Opens `picture` from the document in tab `owner` in the Images editor. */
export async function editPicture(owner: string, picture: DocumentPicture, replace: ReplacePicture): Promise<void> {
  const ws = useWorkspace.getState()
  const shown = open.get(`${owner}\n${picture.key}`)
  if (shown && ws.tabs.some((t) => t.id === shown)) return ws.activate(shown)

  // The Images editor writes PNG and JPEG; anything else opens as one of those.
  let bytes = picture.bytes
  let format = sniffPicture(bytes)
  if (format !== 'png' && format !== 'jpeg') {
    try {
      const { toPngOrJpeg } = await import('./images/decode')
      bytes = (await toPngOrJpeg(bytes, picture.name)).bytes
      format = sniffPicture(bytes)
    } catch {
      await showError('Writan can’t edit this picture.')
      return
    }
  }
  const ownerTitle = useWorkspace.getState().tabs.find((t) => t.id === owner)?.title
  if (!ownerTitle) return

  let key = picture.key
  let shape = aspect(bytes)
  const id = useWorkspace.getState().openPicture(owner, bytes, `Picture in ${ownerTitle}.${format === 'jpeg' ? 'jpg' : 'png'}`, (edited) => {
    const type = sniffPicture(edited) === 'jpeg' ? 'image/jpeg' : 'image/png'
    const next = aspect(edited)
    const reshape = next && shape && Math.abs(next - shape) > 0.005 * Math.max(next, shape) ? next : undefined
    const now = replace(key, edited, type, reshape)
    if (now === null) return false
    open.delete(`${owner}\n${key}`)
    key = now
    shape = next
    open.set(`${owner}\n${key}`, id)
    return true
  })
  open.set(`${owner}\n${key}`, id)
}

/** Height over width, or null when the bytes don't say. */
function aspect(bytes: Uint8Array): number | null {
  const size = rasterDimensions(bytes)
  return size && size.width > 0 && size.height > 0 ? size.height / size.width : null
}
