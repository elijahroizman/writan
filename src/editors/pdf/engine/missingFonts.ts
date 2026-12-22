// Fonts for text in a PDF whose own font isn't in the file, for letters PDFium's fonts don't have.
// Loaded the first time a PDF needs them (see `getPageFonts` in worker.ts).

import liberationSansUrl from '../../../engine/fonts/pdf/LiberationSans-Regular.ttf?url'
import { installedFont } from '../../../lib/pdf/fonts'
import { isTauri } from '../../../lib/platform'
import { WESTERN, type FontWant, type PageFont } from './protocol'
import { JAPANESE, KOREAN, SIMPLIFIED, TRADITIONAL } from './textDrawing'

/** Families by PDFium's number for the script (FontCharset). Noto and Source Han are what most Linux systems have. */
const FAMILIES: Record<number, string[]> = {
  128: [...JAPANESE, 'Noto Sans CJK JP', 'Noto Sans JP', 'Source Han Sans JP'],
  129: [...KOREAN, 'Noto Sans CJK KR', 'Noto Sans KR', 'Source Han Sans KR'],
  134: [...SIMPLIFIED, 'Noto Sans CJK SC', 'Noto Sans SC', 'Source Han Sans CN'],
  136: [...TRADITIONAL, 'Noto Sans CJK TC', 'Noto Sans TC', 'Source Han Sans TW'],
}

/** A font for each script asked for. One the computer has no font for is left out. */
export async function findPageFonts(wants: FontWant[]): Promise<PageFont[]> {
  const out: PageFont[] = []
  for (const charset of new Set(wants.map((w) => w.charset))) {
    if (charset === WESTERN) {
      // Has Greek, Cyrillic, Hebrew and every Latin letter, with Arial's widths. It's bundled a second
      // time as TrueType: unpacking the WOFF2 one would start the PDF exporter while the file opens.
      const res = await fetch(liberationSansUrl)
      if (!res.ok) throw new Error(`Failed to fetch a font: ${res.status}`)
      out.push({ charset, name: 'Liberation Sans', data: new Uint8Array(await res.arrayBuffer()) })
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
