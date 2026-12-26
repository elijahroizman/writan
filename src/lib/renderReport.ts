// Consented rendering reports. Unlike analytics, these carry the document itself, so nothing in
// this module is ever sent from a menu click or another automatic path: the dialog prepares a
// local preview, shows exactly what would go, and only its Send button calls `sendRenderReport`.

import JSZip from 'jszip'
import { canScreenshot, canvasPng, capture } from './capture'
import { basename, isLinux, isMac, isTauri, isWeb, isWindows } from './platform'
import type { DocTab } from '../state/workspace'
import { getEditor, useWorkspace } from '../state/workspace'

/** Cloudflare Workers stop a larger request comfortably before R2 or memory becomes the limit. */
export const MAX_REPORT_FILE_BYTES = 35 * 1024 * 1024

export const DEFAULT_REPORT_URL = 'https://writan-report.floral-bird-5f7a.workers.dev'

/** Days the report service keeps the document and screenshot; RETENTION_DAYS in worker/writan-report. */
export const REPORT_RETENTION_DAYS = 30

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
  /** The file has a password, which `bytes` don't. */
  unprotected: boolean
}

interface TestHooks {
  url?: string
  send?: (zip: Uint8Array) => Promise<unknown> | unknown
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
  const canvas = canScreenshot
    ? await capture(target, {
        // Scale 2 matches a Retina screen and keeps small text legible; larger screenshots cost
        // memory without helping reproduce the layout.
        scale: Math.min(2, Math.max(1, window.devicePixelRatio || 1)),
        // This dialog covers the document while it asks. Other people's presence is
        // collaboration UI, not the document's rendering, and their caret tags carry names, so
        // none of it belongs in a privacy-minimized report.
        hide: '.modal-backdrop:has(.render-report-dialog), .peer-caret, .peer-box, .peer-sel, .peer-tags, .peer-dots',
      })
    : // A browser can't take a screenshot of its page: the editor draws what it shows instead.
      await editor?.preview?.()
  if (!canvas) throw new Error('This document can’t be pictured here. Use the desktop app to report it.')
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
    unprotected: tab.password !== undefined,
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

/** Sends one already-consented report zip. Never call this before the dialog's Send button. */
export async function sendRenderReport(zipBytes: Uint8Array): Promise<void> {
  const hook = testHooks()?.send
  if (hook) {
    await hook(zipBytes)
    return
  }
  const url = `${renderReportUrl()}/reports`
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('render_report_send', zipBytes, { headers: { 'x-url': url } })
    return
  }
  const res = await fetch(url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip' },
    body: zipBytes as Uint8Array<ArrayBuffer>,
  })
  if (!res.ok) throw new Error(`The report service answered ${res.status}.`)
}
