// Save searchable copy: a copy of a PDF with the text of its scanned pages in it, invisible over
// their pictures, so that any app can find, select and copy it. Words that were already recognized
// for Find are used as they are, and the pages still missing are read first. The copy is the file
// itself with the words added after its end (crates/office-pdf/src/ocr_layer.rs).

import { useOcrPacks } from '../../lib/ocr/packs'
import { pdfEngineClient } from '../../lib/pdf/client'
import { loadFontsForOcrLayers } from '../../lib/pdf/fonts'
import { PdfEngine } from './engine/client'
import type { PageInfo } from './engine/protocol'
import type { DocStore } from './engine/store'
import { type OcrProgress, type PageOcrText, recognizePages, textLayer } from './ocr'

export interface SearchableOptions {
  store: DocStore
  password: string
  signal: AbortSignal
  /** The page on screen: the scans nearest it are read first. */
  current: () => number
  /** The pages that are scans now. */
  scans: () => Promise<PageInfo[]>
  /** The document with the changes made so far. `rewritten`: as PDFium writes it, for a file that's a little damaged. */
  bytes: (rewritten: boolean) => Promise<Uint8Array>
  /** Asks whether to go on without the PDF's certificate signature. */
  dropSignature: () => Promise<boolean>
  onProgress: (progress: OcrProgress | null) => void
  onPage: (page: PageInfo) => void
  /** Every scan is read, and the copy is being made. */
  onWriting: () => void
}

export interface SearchableCopy {
  /** Null when no text was found on the scans, or the person didn't want to go on without the signature. */
  bytes: Uint8Array | null
  /** How many words were added. */
  words: number
  /** The numbers of the scanned pages that couldn't be read. */
  unread: number[]
}

export async function searchableCopy(opts: SearchableOptions): Promise<SearchableCopy> {
  const { store, signal, password } = opts
  const langs = () => useOcrPacks.getState().selectedLangs.join('+')
  const idOf = (page: PageInfo) => `${page.key}:${page.rotation}:${langs()}`
  // Pages can be turned, moved or deleted while the scans are read, and other languages chosen.
  const layout = () => store.pages.map(idOf).join()

  const read = new Map<string, PageOcrText>()
  const failed = new Set<string>()
  // Only now: after a change of languages, the store still has the old words for a moment.
  for (const page of store.pages) {
    const text = store.ocrText(page)
    if (text) read.set(idOf(page), text)
  }

  for (;;) {
    signal.throwIfAborted()
    const before = layout()
    const changed = () => layout() !== before
    let scans: PageInfo[]
    try {
      scans = await opts.scans()
    } catch (err) {
      if (changed()) continue
      throw err
    }
    if (changed()) continue
    const missing = scans.filter((page) => !read.has(idOf(page)) && !failed.has(idOf(page)))
    if (missing.length) {
      const run = new AbortController()
      const stop = () => run.abort(signal.reason)
      const check = () => changed() && run.abort()
      signal.addEventListener('abort', stop)
      const unwatch = [store.subscribe(check), useOcrPacks.subscribe(check)]
      try {
        await recognizePages({
          store,
          pages: missing,
          current: opts.current,
          signal: run.signal,
          onProgress: opts.onProgress,
          onPage: (page) => {
            const text = store.ocrText(page)
            if (text) read.set(idOf(page), text)
            opts.onPage(page)
          },
        })
      } catch (err) {
        if (!run.signal.aborted) throw err
      } finally {
        signal.removeEventListener('abort', stop)
        for (const off of unwatch) off()
        opts.onProgress(null)
      }
      if (!run.signal.aborted) for (const page of missing) if (!read.has(idOf(page))) failed.add(idOf(page))
      continue
    }

    opts.onWriting()
    let file = await opts.bytes(false)
    if (changed()) continue
    const places = new Map(store.pages.map((page, i) => [idOf(page), i]))
    const unread = scans.filter((page) => failed.has(idOf(page))).map((page) => places.get(idOf(page))! + 1)
    const layers = scans.flatMap((page) => {
      const text = read.get(idOf(page))
      return text?.words.length ? [textLayer(text, places.get(idOf(page))!, page)] : []
    })
    const words = layers.reduce((n, layer) => n + layer.words.length, 0)
    if (!words) return { bytes: null, words, unread }

    let info
    try {
      info = await pdfEngineClient.inspectPdf(file, signal, password)
    } catch (err) {
      signal.throwIfAborted()
      console.warn('Reading this PDF to add its text failed, so PDFium writes it first', err)
      file = await opts.bytes(true)
      if (changed()) continue
      info = await pdfEngineClient.inspectPdf(file, signal, password)
    }
    if (info.hasDigitalSignature) {
      if (info.encrypted) throw new Error('This PDF is both signed and password-protected, and Writan can’t add text to one that is.')
      if (!(await opts.dropSignature())) return { bytes: null, words, unread }
    }
    const fonts = await loadFontsForOcrLayers(layers)
    const bytes = await pdfEngineClient.injectOcrTextLayer(file, JSON.stringify(layers), fonts, { signal, password, allowSigned: true })
    if (info.encrypted) await checkReadable(bytes, password, file, layers[0].pageIndex)
    return { bytes, words, unread }
  }
}

/**
 * Has PDFium open an encrypted copy and look for the text added to page `index` of `before`. With the
 * wrong key, lopdf writes text that nothing can read, and doesn't notice.
 */
async function checkReadable(copy: Uint8Array, password: string, before: Uint8Array, index: number) {
  const characters = async (bytes: Uint8Array) => {
    const engine = await PdfEngine.create()
    try {
      const { pages } = await engine.call('open', [bytes.slice().buffer, password])
      return (await engine.call('pageTextStats', [pages[index].key])).nonWhitespaceCount
    } finally {
      engine.destroy()
    }
  }
  const [had, has] = await Promise.all([characters(before), characters(copy).catch(() => 0)])
  if (has <= had) throw new Error('Writan can’t add text to this PDF because of how it’s protected.')
}
