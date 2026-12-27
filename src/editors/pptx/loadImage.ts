import { shrinkPicture } from '../../lib/pictures'

/**
 * Read an image for the slide. One far bigger than the slide could ever show (a phone photo,
 * a Retina screenshot) is scaled down to twice the slide's size, which keeps the slide, its
 * thumbnail and the saved file quick. Smaller ones are kept byte for byte.
 */
export async function loadImage(file: File, deck: { width: number; height: number }) {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const type = file.type || 'image/png'
  return (await shrinkPicture(bytes, type, deck.width * 2, deck.height * 2)) ?? { bytes, type, width: 400, height: 300 }
}
