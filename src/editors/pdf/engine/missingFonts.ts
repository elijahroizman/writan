// Fonts for text in a PDF whose own font isn't in the file: the computer's for Chinese, Japanese and
// Korean, and ones made for Arabic and other scripts, from the bundled fonts and the computer's.
// Loaded the first time a PDF needs them (see `askForFonts` in worker.ts).

import { pdfEngineClient } from '../../../lib/pdf/client'
import { installedFont, loadFontsForText } from '../../../lib/pdf/fonts'
import { isTauri } from '../../../lib/platform'
import type { FontAnswer, GlyphsWanted, PageFont } from './protocol'
import { cssFamilies, JAPANESE, KOREAN, SIMPLIFIED, TRADITIONAL, withInstalledFonts } from './textDrawing'

/** Families by PDFium's number for the script (FontCharset). */
const FAMILIES: Record<number, string[]> = { 128: JAPANESE, 129: KOREAN, 134: SIMPLIFIED, 136: TRADITIONAL }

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

/** The fonts `wanted`, each with a glyph for each of its codes. */
export async function makeFonts(wanted: GlyphsWanted[]): Promise<FontAnswer['made']> {
  const out: FontAnswer['made'] = []
  for (const { family, ...rest } of wanted) {
    const text = rest.glyphs.map((g) => g.text).join('')
    out.push(
      await withInstalledFonts('regular', async (installed) =>
        pdfEngineClient.glyphFont({ ...rest, font: `1px ${cssFamilies([family, ...installed])}` }, await loadFontsForText(text, family, 'regular', installed)),
      ),
    )
  }
  return out
}
