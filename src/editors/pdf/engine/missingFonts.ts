// The computer's fonts for Chinese, Japanese and Korean text in a PDF whose own font isn't in the file.
// Loaded the first time a PDF needs them (see `askForFonts` in worker.ts).

import { installedFont } from '../../../lib/pdf/fonts'
import { isTauri } from '../../../lib/platform'
import type { PageFont } from './protocol'
import { JAPANESE, KOREAN, SIMPLIFIED, TRADITIONAL } from './textDrawing'

/** Families by PDFium's number for the script (FontCharset). Noto and Source Han are what most Linux systems have. */
const FAMILIES: Record<number, string[]> = {
  128: [...JAPANESE, 'Noto Sans CJK JP', 'Noto Sans JP', 'Source Han Sans JP'],
  129: [...KOREAN, 'Noto Sans CJK KR', 'Noto Sans KR', 'Source Han Sans KR'],
  134: [...SIMPLIFIED, 'Noto Sans CJK SC', 'Noto Sans SC', 'Source Han Sans CN'],
  136: [...TRADITIONAL, 'Noto Sans CJK TC', 'Noto Sans TC', 'Source Han Sans TW'],
}

/** A font for each script asked for. One the computer has no font for is left out. */
export async function findPageFonts(charsets: number[]): Promise<PageFont[]> {
  const out: PageFont[] = []
  if (!isTauri) return out
  for (const charset of charsets) {
    for (const name of [...(FAMILIES[charset] ?? []), 'Arial Unicode MS']) {
      const data = await installedFont(name)
      if (!data) continue
      out.push({ charset, name, data })
      break
    }
  }
  return out
}
