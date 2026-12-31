// What a right-click on a picture in a document offers.

import { Copy, Pencil } from 'lucide-react'
import type { MenuEntry } from '../components/ui'
import { showError } from './platform'

export interface MenuPicture {
  bytes: () => Uint8Array | Promise<Uint8Array>
  /** Its name in the document, for its format when the bytes don't say. */
  name: string
  /** How much is cut off its left, top, right and bottom, as fractions of it. */
  crop?: readonly [number, number, number, number]
}

/** `onEdit` opens it in the Images editor; null for one that can't be. */
export function pictureItems(picture: MenuPicture, onEdit: (() => void) | null): MenuEntry[] {
  return [
    { label: 'Copy image', icon: <Copy size={14} />, onSelect: () => void copyPicture(picture) },
    ...(onEdit ? [{ label: 'Edit image', icon: <Pencil size={14} />, onSelect: onEdit }] : []),
  ]
}

/** Puts what shows of the picture on the clipboard as a PNG, which other apps take. */
async function copyPicture({ bytes, name, crop = [0, 0, 0, 0] }: MenuPicture) {
  const png = async () => {
    const { decodePicture, encodeCanvas } = await import('./images/decode')
    let c = await decodePicture(await bytes(), name, { vectorSize: 2048 })
    if (crop.some((n) => n)) {
      const [left, top, right, bottom] = crop
      const out = document.createElement('canvas')
      out.width = Math.max(1, Math.round(c.width * (1 - left - right)))
      out.height = Math.max(1, Math.round(c.height * (1 - top - bottom)))
      out.getContext('2d')!.drawImage(c, -left * c.width, -top * c.height)
      c.width = c.height = 0
      c = out
    }
    const data = await encodeCanvas(c, 'image/png')
    c.width = c.height = 0
    return new Blob([data as Uint8Array<ArrayBuffer>], { type: 'image/png' })
  }
  try {
    // Safari wants the item now, with the data still coming.
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': png() })])
  } catch {
    await showError('Writan couldn’t copy this picture.')
  }
}
