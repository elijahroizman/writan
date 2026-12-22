// Fonts for text in a PDF whose own font isn't in the file, for letters PDFium's fonts don't have.
// Loaded the first time a PDF needs them (see `watchFonts` in worker.ts).

import { pdfEngineClient } from '../../../lib/pdf/client'
import { bundledFont, installedFont } from '../../../lib/pdf/fonts'
import { isTauri } from '../../../lib/platform'
import { WESTERN, type PageFont } from './protocol'
import { JAPANESE, KOREAN, SIMPLIFIED, TRADITIONAL } from './textDrawing'

/** Families by PDFium's number for the script (FontCharset). */
const FAMILIES: Record<number, string[]> = { 128: JAPANESE, 129: KOREAN, 134: SIMPLIFIED, 136: TRADITIONAL }

/** The fonts found for these scripts. A script the computer has no font for is left out. */
export async function findPageFonts(charsets: number[]): Promise<PageFont[]> {
  const out: PageFont[] = []
  for (const charset of charsets) {
    if (charset === WESTERN) {
      // Has Greek, Cyrillic, Hebrew and every Latin letter, with Arial's widths.
      out.push({ charset, name: 'Liberation Sans', data: await pdfEngineClient.decodeFont(await bundledFont('liberation-sans:regular')) })
      continue
    }
    if (!isTauri) continue
    for (const name of [...(FAMILIES[charset] ?? []), 'Arial Unicode MS']) {
      const data = await installedFont(name)
      if (!data) continue
      out.push({ charset, name, data })
      break
    }
  }
  return out
}
