// The system's own text recognition: Vision on macOS, Windows.Media.Ocr on Windows, run by the
// backend (src-tauri/src/system_ocr). Linux and the web read with Tesseract (tesseract.ts).

import type { OcrPageInput, OcrPageResult } from './types'

/** Set when the app is built for macOS or Windows (Tauri passes the platform to the build). */
export const SYSTEM_OCR: boolean = __SYSTEM_OCR__

/** The BCP 47 tag of each language in the catalog (catalog.ts). */
const TAGS: Record<string, string> = {
  eng: 'en-US', heb: 'he', ara: 'ar', fra: 'fr-FR', deu: 'de-DE', spa: 'es-ES', ita: 'it-IT',
  por: 'pt-BR', rus: 'ru-RU', chi_sim: 'zh-Hans', jpn: 'ja-JP', kor: 'ko-KR',
}

/**
 * The tags for `langs`, the system's preferred languages first: Windows reads one language at a
 * time, the first it has.
 */
export function systemTags(langs: readonly string[], preferred: readonly string[] = navigator.languages ?? []): string[] {
  const tags = langs.map((code) => TAGS[code] ?? code)
  const primary = (tag: string) => tag.toLowerCase().split('-')[0]
  const rank = (tag: string) => {
    const at = preferred.findIndex((p) => primary(p) === primary(tag))
    return at === -1 ? preferred.length : at
  }
  return tags.map((tag, i) => ({ tag, i })).sort((a, b) => rank(a.tag) - rank(b.tag) || a.i - b.i).map(({ tag }) => tag)
}

/** Whether the system reads the catalog language `code`, given the tags it reads. */
export function systemReads(code: string, tags: readonly string[]): boolean {
  const tag = (TAGS[code] ?? code).toLowerCase()
  const primary = (t: string) => t.toLowerCase().split('-')[0]
  return tags.some((t) => t.toLowerCase() === tag || primary(t) === primary(tag))
}

/** The languages the system reads, as BCP 47 tags. */
export async function systemLanguages(): Promise<string[]> {
  const { invoke } = await import('@tauri-apps/api/core')
  return await invoke<string[]>('ocr_languages')
}

type NativePage = Omit<OcrPageResult, 'pageIndex' | 'widthPt' | 'heightPt'>

export async function recognizeWithSystem(page: OcrPageInput, langs: readonly string[]): Promise<OcrPageResult> {
  const { invoke } = await import('@tauri-apps/api/core')
  const data = new Uint8Array(page.data.buffer, page.data.byteOffset, page.data.byteLength)
  const result = await invoke<NativePage>('ocr_recognize', data, {
    headers: {
      'x-width': String(page.width),
      'x-height': String(page.height),
      'x-channels': String(page.channels ?? 4),
      'x-langs': systemTags(langs).join(','),
    },
  })
  return { ...result, pageIndex: page.pageIndex ?? 0, widthPt: page.widthPt, heightPt: page.heightPt }
}
