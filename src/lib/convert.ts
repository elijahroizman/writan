// One-click file conversion (Convert file…, Export as PDF, Edit as Word document), Copy as
// Markdown, and bundling open tabs into a single PDF. Conversions go only into a format made for
// the content: convertMeta.ts lists them.

import { KINDS } from './kinds'
import { isProtected } from './officeTypes'
import * as platform from './platform'
import type { PdfOcrProgress } from './ocr/pdfOcr'
import type { NotePicture } from './markdownPictures'
import type { DocTab } from '../state/workspace'
import { getEditor, saveNear, useWorkspace } from '../state/workspace'
import type { ConvertFormat, ConvertTarget, PictureFormat } from './convertMeta'
import { canExportMarkdown, canIncludeInPdfBundle, TARGET_INFO, targetsForKind, usesOcr } from './convertMeta'
import { convertDocumentOffThread, markdownOffThread, notesToDocxOffThread } from './convertClient'
import { pickPdfPath, writeAndOpenPdf } from './savePdf'
import { track } from '../state/analytics'
import { kindOf } from './analytics/events'
import { useSettings } from '../state/settings'
import { copyKeptOut } from '../state/keptOut'

export { canExportMarkdown, canIncludeInPdfBundle, targetsForKind, usesOcr, type ConvertFormat, type ConvertTarget, type PictureFormat }

export type OcrStatus = (message: string) => void

const packDownloads = new Map<string, { done: Promise<void>; callers: number }>()

/** Download absent or damaged packs before starting the offline recognizer. */
export async function prepareOcrPacks(langs: string[], signal?: AbortSignal, status?: OcrStatus): Promise<void> {
  const [{ normalizeOcrLangs, useOcrPacks }, { formatBytes, getPackMeta }] = await Promise.all([
    import('./ocr/packs'),
    import('./ocr/catalog'),
  ])
  const codes = normalizeOcrLangs(langs)
  const store = useOcrPacks.getState()
  status?.('Checking language packs…')
  const { installed } = await store.refreshPacks()
  for (const code of codes) {
    signal?.throwIfAborted()
    if ([...installed, ...useOcrPacks.getState().installed].some((pack) => pack.code === code && pack.sha256Verified)) continue
    const meta = getPackMeta(code)!
    const update = () => {
      const progress = useOcrPacks.getState().progress[code]
      status?.(`Downloading ${meta.name} · ${formatBytes(progress?.received ?? 0)} / ${formatBytes(meta.size)}`)
    }
    let download = packDownloads.get(code)
    const alreadyDownloading = !!useOcrPacks.getState().progress[code]
    if (!download && !alreadyDownloading) {
      download = {
        done: store.downloadPack(code).finally(() => packDownloads.delete(code)),
        callers: 0,
      }
      packDownloads.set(code, download)
    }
    if (download) download.callers++
    const unsubscribe = useOcrPacks.subscribe(update)
    update()
    try {
      await new Promise<void>((resolve, reject) => {
        const stop = download ? undefined : useOcrPacks.subscribe(({ progress }) => {
          if (!progress[code]) finish(resolve)
        })
        const finish = (settle: () => void) => {
          signal?.removeEventListener('abort', abort)
          stop?.()
          settle()
        }
        const abort = () => finish(() => reject(signal?.reason))
        signal?.addEventListener('abort', abort, { once: true })
        if (download) void download.done.then(() => finish(resolve), (err) => finish(() => reject(err)))
        if (signal?.aborted) abort()
      })
    } finally {
      unsubscribe()
      if (download && --download.callers === 0 && signal?.aborted && packDownloads.get(code) === download) {
        void store.cancelDownload(code).catch(() => {})
      }
    }
  }
  await store.ensurePacks(codes, signal)
}

export function pdfOcrStatus(progress: PdfOcrProgress): string {
  const { done, total, pageIndex } = progress
  return `Recognizing page ${pageIndex + 1} · ${done} / ${total} complete`
}

export async function recognizeImage(bytes: Uint8Array, name: string, signal?: AbortSignal, status?: OcrStatus) {
  track('feature_used', { feature: 'ocr', kind: 'image' })
  const { useOcrPacks } = await import('./ocr/packs')
  const langs = useOcrPacks.getState().selectedLangs
  await prepareOcrPacks(langs, signal, status)
  const { ocrImageBytes } = await import('./ocr/pdfOcr')
  status?.('Recognizing text…')
  return await ocrImageBytes(bytes, name, langs, signal)
}

/** An OCR export picks a fresh destination, so it cannot replace its source. */
export async function saveOcrCopy(name: string, bytes: Uint8Array, near: string | null, signal?: AbortSignal, from?: string): Promise<boolean> {
  signal?.throwIfAborted()
  if (!platform.isTauri) return platform.saveBytesAs(name, bytes)
  const path = await platform.pickSavePath(name, name.split('.').pop()!, near)
  if (!path) return false
  if (await platform.pathExists(path)) throw new Error('Choose a new file name for the OCR copy.')
  signal?.throwIfAborted()
  copyKeptOut({ tab: from, file: near }, { file: path })
  await platform.writeFile(path, bytes, { noClobber: true })
  return true
}

// Export helpers live in convertMeta.ts and are re-exported above.

export function fileNameForTab(tab: DocTab): string {
  if (tab.path && !tab.path.startsWith('browser:')) return platform.basename(tab.path)
  const ext = KINDS[tab.kind]?.extensions[0] ?? tab.kind
  return `${tab.title}.${ext}`
}

/** The folder a tab's file is in, up to its last slash, for a sheet's header that says it. */
export const folderOf = (tab: DocTab) => (tab.path?.startsWith('browser:') ? '' : (tab.path?.replace(/[^\\/]*$/, '') ?? ''))

/** Reads the live bytes of an open tab (including unsaved edits if its editor is mounted). */
export async function readTabBytes(tab: DocTab): Promise<Uint8Array> {
  const editor = getEditor(tab.id)
  if (editor) {
    editor.prepareSave?.()
    // A CSV file whose encoding someone chose, as Unicode: whatever reads the bytes would guess again.
    if (tab.kind === 'csv') return editor.exportCsv?.() ?? (await editor.getBytes())
    return await editor.getBytes()
  }
  const bytes = tab.bytes ?? (tab.path ? await platform.readFile(tab.path) : new Uint8Array(0))
  if (isProtected(bytes)) throw new Error(`“${tab.title}” is protected with a password. Show it and type the password first.`)
  return bytes
}

function liveMarkdown(tab: DocTab): Uint8Array | undefined {
  if (tab.kind !== 'xlsx') return
  const editor = getEditor(tab.id)
  if (!editor?.exportMarkdown) return
  editor.prepareSave?.()
  return editor.exportMarkdown()
}

/** Converts an open tab into clean Markdown suitable for feeding to LLMs. */
export async function tabToMarkdown(tab: DocTab): Promise<string> {
  const live = liveMarkdown(tab)
  if (live) return new TextDecoder().decode(live)
  const bytes = await readTabBytes(tab)
  if (tab.kind === 'pdf') return await pdfToMarkdown(bytes, getEditor(tab.id)?.getPassword?.() ?? '', getEditor(tab.id)?.getLayers?.())
  return markdownOffThread(bytes, fileNameForTab(tab))
}

/** Converts an open tab to `target` format bytes. */
interface ConvertOptions {
  signal?: AbortSignal
  onProgress?: OcrStatus
  /** Called synchronously right when the converted file opens in a new tab, before the Promise resolves. */
  onOpened?: () => void
}

export async function convertTab(tab: DocTab, target: ConvertFormat, options: ConvertOptions = {}): Promise<{ bytes: Uint8Array; name: string }> {
  const name = `${tab.title}.${TARGET_INFO[target].extension}`
  const { signal, onProgress } = options
  if (!targetsForKind(tab.kind, target === 'jpg' || target === 'png' ? target : null).some((t) => t.format === target)) {
    throw new Error(`Writan doesn’t convert this file to ${TARGET_INFO[target].label}.`)
  }
  if (target === 'jpg' || target === 'png') {
    signal?.throwIfAborted()
    const editor = getEditor(tab.id)
    if (!editor?.encodePicture) throw new Error('Show the picture first, then convert it.')
    return { bytes: await editor.encodePicture(target), name }
  }
  if (tab.kind === 'pdf' && target === 'docx') {
    // Only the pages are read: a Word copy leaves the PDF, and any signature on it, as it was.
    const pdfBytes = await readTabBytes(tab)
    const { pdfToDocx } = await import('./pdfToDocx')
    const ai = useSettings.getState().labs.pdfToWordAi
    const bytes = await pdfToDocx({
      pdfBytes,
      password: getEditor(tab.id)?.getPassword?.() ?? '',
      layers: getEditor(tab.id)?.getLayers?.(),
      title: tab.title,
      tableModel: ai,
      mathModel: ai,
      signal,
      onProgress,
      recognize: async (engine, pages, indices) => {
        const { useOcrPacks } = await import('./ocr/packs')
        const langs = useOcrPacks.getState().selectedLangs
        await prepareOcrPacks(langs, signal, onProgress)
        const { recognizePdfPages } = await import('./ocr/pdfOcr')
        return await recognizePdfPages({ engine, pages, indices, langs, signal, onProgress: (progress) => onProgress?.(pdfOcrStatus(progress)) })
      },
    })
    return { bytes, name }
  }
  if (target === 'pdf') {
    const bytes = await tabToPdf(tab, undefined, signal)
    return { bytes, name }
  }
  if (target === 'csv' && tab.kind === 'xlsx') {
    signal?.throwIfAborted()
    const editor = getEditor(tab.id)
    if (editor?.exportCsv) {
      editor.prepareSave?.()
      const bytes = editor.exportCsv()
      if (bytes) return { bytes, name }
    }
  }
  const srcBytes = await readTabBytes(tab)
  if ((tab.kind === 'md' || tab.kind === 'txt') && target === 'docx') return { bytes: await noteToDocx(tab, srcBytes, signal), name }
  // CSV and Excel.
  const out = await convertDocumentOffThread(srcBytes, fileNameForTab(tab), target, signal)
  return { bytes: new Uint8Array(out), name }
}

/**
 * One-click convert: converts the tab (or active tab) to `target`, then either opens the result
 * as a new unsaved tab or prompts to save it directly to disk.
 */
export async function convertAndDeliver(tabId: string | undefined, target: ConvertFormat, mode: 'open' | 'save' = 'open', options?: ConvertOptions): Promise<boolean> {
  const ws = useWorkspace.getState()
  const tab = ws.tabs.find((t) => t.id === (tabId ?? ws.activeId))
  if (!tab) return false
  try {
    const { bytes, name } = await convertTab(tab, target, options)
    options?.signal?.throwIfAborted()
    const exported = (delivery: 'open' | 'save') => track('document_exported', { from_kind: kindOf(tab.kind), to_format: target, delivery })
    const near = saveNear(tab)
    const opened = mode === 'open' && ws.openUnsaved(bytes, name, { near, from: tab.id })
    if (opened) {
      options?.onOpened?.()
      exported('open')
      return true
    }
    const saved = usesOcr(tab.kind, target) ? await saveOcrCopy(name, bytes, near, options?.signal, tab.id) : await platform.saveBytesAs(name, bytes, near, undefined, tab.id)
    if (saved) exported('save')
    return saved
  } catch (err) {
    if (options?.signal?.aborted || (err instanceof DOMException && err.name === 'AbortError')) return false
    if (options) throw err
    await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t convert file')
    return false
  }
}

/** File › Export as PDF: asks where to save the PDF, then opens it. */
export async function exportPdf(tabId?: string): Promise<boolean> {
  const ws = useWorkspace.getState()
  const tab = ws.tabs.find((t) => t.id === (tabId ?? ws.activeId))
  if (!tab) return false
  try {
    const { bytes, name } = await convertTab(tab, 'pdf')
    const path = await pickPdfPath(name, saveNear(tab))
    if (!path) return false
    copyKeptOut({ tab: tab.id }, { file: path })
    await writeAndOpenPdf(path, bytes)
    track('document_exported', { from_kind: kindOf(tab.kind), to_format: 'pdf', delivery: 'save' })
    return true
  } catch (err) {
    await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t export as PDF')
    return false
  }
}

/** Copies the active (or specified) tab as clean LLM-ready Markdown to the clipboard. */
export async function copyTabAsMarkdown(tabId?: string): Promise<string | null> {
  const ws = useWorkspace.getState()
  const tab = ws.tabs.find((t) => t.id === (tabId ?? ws.activeId))
  if (!tab || !canExportMarkdown(tab.kind)) return null
  const md = await tabToMarkdown(tab)
  await navigator.clipboard.writeText(md)
  track('document_exported', { from_kind: kindOf(tab.kind), to_format: 'md', delivery: 'copy' })
  return md
}

// ── PDF rendering per document kind

/** Renders any supported open tab to PDF bytes. */
export async function tabToPdf(tab: DocTab, title?: string, signal?: AbortSignal): Promise<Uint8Array> {
  if (tab.kind === 'xlsx') {
    signal?.throwIfAborted()
    const editor = getEditor(tab.id)
    if (editor?.exportSheetPdf) {
      editor.prepareSave?.()
      const pdf = await editor.exportSheetPdf(fileNameForTab(tab), folderOf(tab), signal)
      if (pdf) return pdf
    }
  }
  const docTitle = title ?? tab.title
  if (tab.kind === 'pptx') {
    signal?.throwIfAborted()
    const editor = getEditor(tab.id)
    if (editor?.slidesPdfSnapshot) editor.prepareSave?.()
    const source = await editor?.slidesPdfSnapshot?.() ?? await readTabBytes(tab)
    const { exportSlidesToPdf } = await import('./pdf/exporter')
    return exportSlidesToPdf(source, docTitle, signal)
  }
  if (tab.kind === 'docx') {
    const editor = getEditor(tab.id)
    if (editor?.wordPdfSnapshot) {
      editor.prepareSave?.()
      const snapshot = await editor.wordPdfSnapshot()
      if (snapshot) {
        const { exportWordToPdf } = await import('./pdf/exporter')
        return exportWordToPdf(snapshot, docTitle)
      }
    }
  }
  const bytes = await readTabBytes(tab)
  switch (tab.kind) {
    case 'pdf':
      return bytes
    case 'docx':
      return await docxBytesToPdf(bytes, docTitle)
    case 'xlsx':
    case 'csv':
      return await sheetBytesToPdf(bytes, fileNameForTab(tab), folderOf(tab), signal)
    case 'md':
    case 'txt':
      return await docxBytesToPdf(await noteToDocx(tab, bytes, signal), docTitle)
    case 'image':
      return await imageBytesToPdf(bytes, fileNameForTab(tab))
    default:
      throw new Error(`“${tab.title}” (${tab.kind}) can’t be exported to PDF yet.`)
  }
}

/** A Markdown or text tab as Word, with the pictures a note shows. */
async function noteToDocx(tab: DocTab, bytes: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
  let pictures: NotePicture[] = []
  if (tab.kind === 'md') {
    const { notePictures } = await import('./markdownPictures')
    pictures = await notePictures(new TextDecoder().decode(bytes), tab.path, signal)
  }
  return notesToDocxOffThread(bytes, fileNameForTab(tab), pictures, signal)
}

async function docxBytesToPdf(bytes: Uint8Array, title?: string): Promise<Uint8Array> {
  const { exportWordToPdf } = await import('./pdf/exporter')
  return await exportWordToPdf(bytes, title)
}

async function sheetBytesToPdf(bytes: Uint8Array, name: string, folder: string, signal?: AbortSignal): Promise<Uint8Array> {
  const { exportSheetsToPdf } = await import('./pdf/exporter')
  return await exportSheetsToPdf(bytes, name, folder, signal)
}

async function imageBytesToPdf(bytes: Uint8Array, name: string): Promise<Uint8Array> {
  const { exportImageToPdf } = await import('./pdf/exporter')
  return await exportImageToPdf(bytes, name)
}

// ── PDFium lossless merge & text extraction

export type PdfInput = Uint8Array | { bytes: Uint8Array; password?: string }

/** Merges multiple PDF byte buffers into a single PDF using PDFium. */
export async function mergePdfBytes(pdfs: PdfInput[]): Promise<Uint8Array> {
  if (pdfs.length === 0) throw new Error('Choose at least one document to merge.')
  const norm = pdfs.map((p) => (p instanceof Uint8Array ? { bytes: p, password: '' } : { bytes: p.bytes, password: p.password ?? '' }))
  if (norm.length === 1) return norm[0].bytes
  const { PdfEngine } = await import('../editors/pdf/engine/client')
  const engine = await PdfEngine.create()
  try {
    const first = await engine.call('open', [norm[0].bytes.slice().buffer, norm[0].password])
    let pageCount = first.pages.length
    for (let i = 1; i < norm.length; i++) {
      const res = await engine.call('insertPdf', [pageCount, norm[i].bytes.slice().buffer, norm[i].password])
      pageCount = res.pages.length
    }
    const saved = await engine.call('save', [])
    return new Uint8Array(saved)
  } finally {
    engine.destroy()
  }
}

/** Bundles the given open tabs (in order) into a single merged PDF. */
export async function bundleTabsToPdf(
  tabs: DocTab[],
  onProgress?: (done: number, total: number, currentTitle: string) => void,
): Promise<Uint8Array> {
  if (!tabs.length) throw new Error('Choose at least one open file to bundle.')
  track('feature_used', { feature: 'bundle_pdf' })
  const pdfs: PdfInput[] = []
  for (let i = 0; i < tabs.length; i++) {
    onProgress?.(i, tabs.length, tabs[i].title)
    const bytes = await tabToPdf(tabs[i])
    const password = tabs[i].kind === 'pdf' ? (getEditor(tabs[i].id)?.getPassword?.() ?? '') : ''
    pdfs.push({ bytes, password })
  }
  onProgress?.(tabs.length, tabs.length, 'Merging PDF…')
  return await mergePdfBytes(pdfs)
}

/** Extracts clean Markdown text from a PDF using PDFium. */
async function pdfToMarkdown(bytes: Uint8Array, password = '', layers: Record<number, boolean> = {}): Promise<string> {
  const [{ PdfEngine }, { buildPageText, textOf }] = await Promise.all([import('../editors/pdf/engine/client'), import('../editors/pdf/text/model')])
  const engine = await PdfEngine.create()
  try {
    const opened = await engine.call('open', [bytes.slice().buffer, password, layers])
    const multi = opened.pages.length > 1
    const sections: string[] = []
    for (let i = 0; i < opened.pages.length; i++) {
      const page = opened.pages[i]
      const glyphs = await engine.call('glyphs', [page.key])
      const text = textOf(buildPageText(glyphs, [], page.width, page.height)).trim()
      if (!text) continue
      sections.push(multi ? `## Page ${i + 1}\n\n${text}` : text)
    }
    return sections.length ? `${sections.join('\n\n')}\n` : ''
  } finally {
    engine.destroy()
  }
}
