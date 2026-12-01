// Consented rendering reports. Unlike analytics, these carry the document itself, so nothing in
// this module is ever sent from a menu click or another automatic path: the dialog prepares a
// local preview, shows exactly what would go, and only its Send button calls `sendRenderReport`.

import html2canvas from 'html2canvas'
import JSZip from 'jszip'
import { basename, isLinux, isMac, isTauri, isWeb, isWindows } from './platform'
import type { DocTab } from '../state/workspace'
import { getEditor, useWorkspace } from '../state/workspace'

/** Cloudflare Workers stop a larger request comfortably before R2 or memory becomes the limit. */
export const MAX_REPORT_FILE_BYTES = 35 * 1024 * 1024

export const DEFAULT_REPORT_URL = 'https://writan-report.floral-bird-5f7a.workers.dev'

export interface PreparedRenderReport {
  tabId: string
  fileName: string
  extension: string
  kind: DocTab['kind']
  bytes: Uint8Array
  screenshot: Uint8Array
  screenshotWidth: number
  screenshotHeight: number
  screenshotDataUrl: string
}

interface TestHooks {
  url?: string
  send?: (zip: Uint8Array) => Promise<{ issueUrl?: string } | null | undefined> | { issueUrl?: string } | null | undefined
}

const testHooks = () =>
  import.meta.env.VITE_TEST_HOOKS ? (globalThis as { __renderReportTest?: TestHooks }).__renderReportTest : undefined

export function renderReportUrl(): string {
  return (testHooks()?.url ?? (import.meta.env.VITE_RENDER_REPORT_URL as string | undefined) ?? DEFAULT_REPORT_URL).replace(/\/+$/, '')
}

function extensionOfTitle(tab: DocTab): string {
  const name = tab.path ? basename(tab.path) : tab.title
  const dot = name.lastIndexOf('.')
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : ''
  return /^[a-z0-9]{1,12}$/.test(ext) ? ext : tab.kind
}

/** Tabs strip the extension for display; reports keep the file's real name. */
function fileNameOf(tab: DocTab, extension: string): string {
  if (tab.path) return basename(tab.path)
  return tab.title.toLowerCase().endsWith(`.${extension}`) ? tab.title : `${tab.title}.${extension}`
}

function reportSelector(tabId: string): string {
  const escaped = typeof CSS !== 'undefined' && CSS.escape ? CSS.escape(tabId) : tabId.replace(/"/g, '\\"')
  return `.views [data-report-tab="${escaped}"]`
}

function editorElement(tabId: string): HTMLElement {
  const el = document.querySelector<HTMLElement>(reportSelector(tabId))
  if (!el) throw new Error('The document view is not on screen.')
  return el
}


// Chromium resolves color-mix() to color(srgb …). html2canvas' CSS parser predates that
// notation and rejects the whole capture, so those computed colors are rewritten to rgba()
// in the clone. Only color(srgb) is needed for Writan's color-mix() use; ordinary hex/rgb
// values already pass through unchanged.
function colorChannel(value: string): number {
  if (value === 'none') return 0
  const n = parseFloat(value)
  return Math.max(0, Math.min(255, Math.round(value.endsWith('%') ? n * 2.55 : n * 255)))
}

function alphaChannel(value: string | undefined): number {
  if (!value || value === 'none') return 1
  const n = parseFloat(value)
  return Math.max(0, Math.min(1, value.endsWith('%') ? n / 100 : n))
}

function rgbColor(_match: string, r: string, g: string, b: string, a?: string): string {
  const alpha = Math.round(alphaChannel(a) * 1000) / 1000
  const channels = `${colorChannel(r)}, ${colorChannel(g)}, ${colorChannel(b)}`
  return alpha >= 1 ? `rgb(${channels})` : `rgba(${channels}, ${alpha})`
}

function rgbaColors(value: string): string {
  return value.replace(/color\(srgb\s+([^\s)]+)\s+([^\s)]+)\s+([^\s)]+)(?:\s*\/\s*([^\s)]+))?\)/gi, rgbColor)
}

const COLOR_PROPS = [
  'color',
  'background-color',
  'border-top-color',
  'border-right-color',
  'border-bottom-color',
  'border-left-color',
  'outline-color',
  'text-decoration-color',
  'column-rule-color',
  'caret-color',
  'box-shadow',
  'text-shadow',
  'fill',
  'stroke',
]

const CLONE_COLOR_ATTR_PREFIX = 'data-render-report-color-fix'

interface CloneColorFix {
  element: HTMLElement
  index: number
  styles: [string, string][]
}

interface CloneColorMarks {
  token: string
  fixes: CloneColorFix[]
}

let cloneColorMarkRun = 0

/**
 * Marks original elements whose computed color(srgb) values need rgba() inline styles in
 * html2canvas' clone. Positions in the clone are unreliable: html2canvas may insert nodes of
 * its own while cloning spellcheck or other overlay content, so the clone lookup uses these
 * attributes rather than child indexes. Each capture gets its own attribute name so overlapping
 * captures cannot overwrite or clear one another's marks. `clearCloneColorMarks` removes them
 * again, including copies made when a live overlay re-renders itself while capture is in flight.
 */
function markCloneColorFixes(target: HTMLElement): CloneColorMarks {
  const elements = [target, ...target.querySelectorAll<HTMLElement>('*')]
  const fixes: CloneColorFix[] = []
  const token = `r${++cloneColorMarkRun}`
  const attr = `${CLONE_COLOR_ATTR_PREFIX}-${token}`
  for (const el of elements) {
    const computed = getComputedStyle(el)
    const styles: [string, string][] = []
    for (const prop of COLOR_PROPS) {
      const value = computed.getPropertyValue(prop)
      if (!value.includes('color(')) continue
      const fixed = rgbaColors(value)
      if (fixed !== value) styles.push([prop, fixed])
    }
    if (!styles.length) continue
    const fix = { element: el, index: fixes.length, styles }
    el.setAttribute(attr, String(fix.index))
    fixes.push(fix)
  }
  return { token, fixes }
}

function clearCloneColorMarks(marks: CloneColorMarks) {
  const attr = `${CLONE_COLOR_ATTR_PREFIX}-${marks.token}`
  for (const fix of marks.fixes) fix.element.removeAttribute(attr)
  for (const el of document.querySelectorAll(`[${attr}]`)) el.removeAttribute(attr)
}

function applyCloneColorFixes(documentClone: Document, tabId: string, marks: CloneColorMarks) {
  if (!marks.fixes.length) return
  const target = documentClone.querySelector<HTMLElement>(reportSelector(tabId))
  if (!target) return
  for (const fix of marks.fixes) {
    const selector = `[${CLONE_COLOR_ATTR_PREFIX}-${marks.token}="${fix.index}"]`
    const el = target.matches(selector) ? target : target.querySelector<HTMLElement>(selector)
    if (!el) continue
    for (const [prop, value] of fix.styles) el.style.setProperty(prop, value)
  }
}

async function canvasPng(canvas: HTMLCanvasElement): Promise<Uint8Array> {
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
  if (!blob) throw new Error('The screenshot could not be made.')
  return new Uint8Array(await blob.arrayBuffer())
}

/**
 * Reads the editor's current bytes and draws the active document view into a PNG. Everything
 * stays local here; the preview dialog uses the result to show exactly what consent covers.
 */
export async function prepareRenderReport(tabId: string): Promise<PreparedRenderReport> {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab) throw new Error('That document is no longer open.')
  const editor = getEditor(tabId)
  editor?.prepareSave?.()
  const bytes = editor ? await editor.getBytes() : tab.bytes
  if (!bytes?.length) throw new Error('There is no document to report yet.')
  if (bytes.length > MAX_REPORT_FILE_BYTES) {
    throw new Error(`Files over ${Math.floor(MAX_REPORT_FILE_BYTES / 1024 / 1024)} MB can't be sent with a rendering report yet.`)
  }

  const target = editorElement(tabId)
  const colorMarks = markCloneColorFixes(target)
  // Scale 2 matches a Retina screen and keeps small text legible; larger screenshots cost memory
  // without helping reproduce the layout.
  const scale = Math.min(2, Math.max(1, window.devicePixelRatio || 1))
  let canvas: HTMLCanvasElement
  try {
    canvas = await html2canvas(target, {
      scale,
      backgroundColor: rgbaColors(getComputedStyle(target).backgroundColor || getComputedStyle(document.body).backgroundColor),
      logging: false,
      useCORS: true,
      // Other people's presence is collaboration UI, not the document's rendering, and their
      // caret tags carry names. Peer selections/boxes are ephemeral too, so none of it belongs
      // in a privacy-minimized report.
      ignoreElements: (el) => el instanceof Element && !!el.closest('.peer-caret, .peer-box, .peer-sel, .peer-tags, .peer-dots'),
      onclone: (documentClone) => applyCloneColorFixes(documentClone, tabId, colorMarks),
    })
  } finally {
    clearCloneColorMarks(colorMarks)
  }
  const screenshot = await canvasPng(canvas)
  return {
    tabId,
    fileName: fileNameOf(tab, extensionOfTitle(tab)),
    extension: extensionOfTitle(tab),
    kind: tab.kind,
    bytes,
    screenshot,
    screenshotWidth: canvas.width,
    screenshotHeight: canvas.height,
    screenshotDataUrl: canvas.toDataURL('image/png'),
  }
}

function platformName(): string {
  if (isWeb) return 'web'
  if (isMac) return 'macos'
  if (isWindows) return 'windows'
  if (isLinux) return 'linux'
  return 'other'
}

/** Packs the document, screenshot and their metadata into one zip for upload. */
export async function renderReportZip(report: PreparedRenderReport, note: string): Promise<Uint8Array> {
  const zip = new JSZip()
  const metadata = {
    schema: 1,
    purpose: 'rendering-report',
    fileName: report.fileName,
    kind: report.kind,
    appVersion: __APP_VERSION__,
    platform: platformName(),
    language: navigator.language || 'other',
    documentBytes: report.bytes.length,
    note,
    screenshot: { file: 'screenshot.png', width: report.screenshotWidth, height: report.screenshotHeight, bytes: report.screenshot.length },
  }
  zip.file('report.json', JSON.stringify(metadata, null, 2))
  zip.file(`document.${report.extension}`, report.bytes)
  zip.file('screenshot.png', report.screenshot)
  return zip.generateAsync({ type: 'uint8array', compression: 'STORE' })
}

async function parseResponse(res: Response): Promise<{ issueUrl?: string }> {
  if (!res.ok) throw new Error(`The report service answered ${res.status}.`)
  return (await res.json().catch(() => ({}))) as { issueUrl?: string }
}

/** Sends one already-consented report zip. Never call this before the dialog's Send button. */
export async function sendRenderReport(zipBytes: Uint8Array): Promise<{ issueUrl?: string }> {
  const hook = testHooks()?.send
  if (hook) return (await hook(zipBytes)) ?? {}
  const url = `${renderReportUrl()}/reports`
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core')
    return await invoke<{ issueUrl?: string }>('render_report_send', zipBytes, { headers: { 'x-url': url } })
  }
  const res = await fetch(url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip' },
    body: zipBytes as Uint8Array<ArrayBuffer>,
  })
  return parseResponse(res)
}
