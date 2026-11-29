// TIFF pictures (scanners and fax software save them) decode natively only in Safari's engine.
// Elsewhere UTIF.js (MIT) reads them: uncompressed, LZW, Deflate, PackBits, JPEG and the CCITT
// fax codings scans use. It's a chunk of its own, loaded the first time a TIFF needs it.

/// <reference path="./utif.d.ts" />
import UTIF from 'utif'

/** The first page of a TIFF. */
export function decodeTiff(bytes: Uint8Array): ImageData {
  const buffer = bytes.slice().buffer
  const pages = UTIF.decode(buffer)
  for (const page of pages) {
    UTIF.decodeImage(buffer, page, pages)
    // A page without a size is a thumbnail's or EXIF data's directory, not a picture.
    if (!page.width || !page.height) continue
    const rgba = UTIF.toRGBA8(page)
    return new ImageData(new Uint8ClampedArray(rgba.buffer as ArrayBuffer, rgba.byteOffset, page.width * page.height * 4), page.width, page.height)
  }
  throw new Error('This TIFF file has no picture in it.')
}
