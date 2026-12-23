// Draws the text of a form field or text box whose letters PDFium has no font for, as a one-page
// PDF with a subset of the font embedded. PDFium only has the 14 standard fonts, which stop at
// Western European letters. Loaded the first time a text needs it.

import { pdfEngineClient } from '../../../lib/pdf/client'
import { hasInstalledFont, loadFontsForText, type FontVariantName } from '../../../lib/pdf/fonts'
import { isTauri } from '../../../lib/platform'
import type { TextBox, TextDrawing, UndrawnText } from './protocol'

/** Families for each script, likeliest first. Noto Sans CJK and Source Han Sans are what most Linux systems have. */
export const JAPANESE = ['Yu Gothic', 'Meiryo', 'MS Gothic', 'IPAexGothic', 'IPAGothic', 'TakaoGothic', 'VL Gothic', 'Noto Sans CJK JP', 'Noto Sans JP', 'Source Han Sans JP']
export const SIMPLIFIED = ['Microsoft YaHei', 'DengXian', 'SimHei', 'SimSun', 'Heiti SC', 'STHeiti', 'WenQuanYi Zen Hei', 'WenQuanYi Micro Hei', 'Droid Sans Fallback', 'Noto Sans CJK SC', 'Noto Sans SC', 'Source Han Sans CN']
export const TRADITIONAL = ['Microsoft JhengHei', 'PMingLiU', 'MingLiU', 'Heiti TC', 'AR PL UMing TW', 'Noto Sans CJK TC', 'Noto Sans TC', 'Source Han Sans TW']
export const KOREAN = ['Malgun Gothic', 'Gulim', 'AppleGothic', 'NanumGothic', 'Nanum Gothic', 'UnDotum', 'Noto Sans CJK KR', 'Noto Sans KR', 'Source Han Sans KR']
/** Fonts with letters of many scripts, or symbols. */
const BROAD = ['Arial Unicode MS', 'Segoe UI', 'Nirmala UI', 'Leelawadee UI', 'Ebrima', 'Segoe UI Symbol', 'Segoe UI Emoji', 'DejaVu Sans', 'FreeSerif', 'FreeSans']
/** Scripts with a Noto font of their own, as Linux installs them. */
const NOTO_SCRIPTS = ['Thai', 'Devanagari', 'Bengali', 'Tamil', 'Telugu', 'Gujarati', 'Gurmukhi', 'Kannada', 'Malayalam', 'Sinhala', 'Khmer', 'Lao', 'Myanmar', 'Georgian', 'Armenian', 'Ethiopic']

/** The font families that may have `letters`, likeliest first. */
function familiesFor(letters: string): string[] {
  const has = (script: string) => new RegExp(`\\p{Script=${script}}`, 'u').test(letters)
  const kana = has('Hiragana') || has('Katakana')
  const hangul = has('Hangul')
  const out: string[] = []
  if (kana || hangul || has('Han')) {
    // Chinese characters are drawn a little differently in each language: go by the text, then by the person's language.
    const language = navigator.language.toLowerCase()
    if (kana) out.push(...JAPANESE)
    if (hangul) out.push(...KOREAN)
    if (language.startsWith('ja')) out.push(...JAPANESE)
    if (/^zh-(tw|hk|mo|hant)/.test(language)) out.push(...TRADITIONAL)
    out.push(...SIMPLIFIED, ...TRADITIONAL, ...JAPANESE, ...KOREAN)
  }
  out.push(...NOTO_SCRIPTS.filter(has).map((script) => `Noto Sans ${script}`), ...BROAD)
  return [...new Set(out)]
}

/** Tries `attempt` with more and more of the computer's fonts, until none of its letters is missing or no font helps. */
export async function withInstalledFonts<T extends { missing: string }>(variant: FontVariantName, attempt: (installed: string[]) => Promise<T>): Promise<T> {
  let best = await attempt([])
  if (!isTauri || !best.missing) return best
  const installed: string[] = []
  for (const name of familiesFor(best.missing)) {
    if (!(await hasInstalledFont(name, variant))) continue
    const next = await attempt([...installed, name])
    if (next.missing.length >= best.missing.length) continue
    installed.push(name)
    best = next
    if (!best.missing) break
  }
  return best
}

export const cssFamilies = (families: string[]) => families.map((name) => `"${name}"`).join(', ')

async function draw(box: TextBox): Promise<{ pdf: ArrayBuffer; missing: string }> {
  const { family, bold, italic, ...rest } = box
  const variant: FontVariantName = bold && italic ? 'bold-italic' : bold ? 'bold' : italic ? 'italic' : 'regular'
  const { pdf, missing } = await withInstalledFonts(variant, async (installed) => {
    const font = `${bold ? 'bold ' : ''}${italic ? 'italic ' : ''}1px ${cssFamilies([family, ...installed])}`
    return pdfEngineClient.textBox(JSON.stringify({ ...rest, font }), await loadFontsForText(box.text, family, variant, installed))
  })
  return { pdf: pdf.slice().buffer, missing }
}

/** Each text's drawing, and the letters no font on this computer has. */
export async function drawTexts(texts: UndrawnText[]): Promise<{ drawings: TextDrawing[]; missing: string }> {
  const drawings: TextDrawing[] = []
  let missing = ''
  for (const { key, id, token, box } of texts) {
    const made = await draw(box)
    missing += made.missing
    drawings.push({ key, id, token, pdf: made.pdf })
  }
  return { drawings, missing }
}
