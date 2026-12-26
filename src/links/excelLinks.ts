import { useCallback, useEffect, useRef, useState } from 'react'
import type { ChartView, RangeCellSnapshot, RangeSnapshot, SheetsEngine } from '../engine/sheets/engine'
import { columnName } from '../lib/columnName'
import { useLivingText, validLink, type TextEditor, type TextLink } from './livingText'
import type { DocTab } from '../state/workspace'
import { readFile } from '../lib/platform'

export const EXCEL_LINK_PREFIX = 'writan:excel-link:'
export const EXCEL_LINKS_PART = 'writan/excel-links.json'
export const EXCEL_LINK_CLIPBOARD = 'application/x-writan-excel-link'

export interface ExcelLink {
  id: string
  kind: 'range' | 'chart'
  workbookName: string
  workbookPath: string | null
  workbookTabId?: string
  sheet: string
  range?: string
  chartIndex?: number
  chartTitle?: string
  autoUpdate: boolean
  lastUpdatedAt: number
}

export interface ExcelClipboardLink {
  workbookTabId: string
  workbookName: string
  workbookPath: string | null
  sheet: string
  range: string
}

export interface OpenWorkbook {
  tabId: string
  name: string
  path: string | null
  engine: SheetsEngine
}

export function linkTagFor(id: string): string {
  return `${EXCEL_LINK_PREFIX}${id}`
}

export function linkIdFromTag(tag: string | null | undefined): string | null {
  if (!tag || !tag.startsWith(EXCEL_LINK_PREFIX)) return null
  return tag.slice(EXCEL_LINK_PREFIX.length)
}

export function selectionToA1(anchor: [number, number], focus: [number, number]): string {
  const r0 = Math.min(anchor[0], focus[0]) + 1
  const c0 = Math.min(anchor[1], focus[1])
  const r1 = Math.max(anchor[0], focus[0]) + 1
  const c1 = Math.max(anchor[1], focus[1])
  const a = `${columnName(c0)}${r0}`
  const b = `${columnName(c1)}${r1}`
  return a === b ? a : `${a}:${b}`
}

// ---- Live open-workbook registry ----

interface RegistryEntry {
  workbook: OpenWorkbook
  revision: number
  unsub: () => void
}

const registry = new Map<string, RegistryEntry>()
const workbookListeners = new Set<(changedTabId?: string) => void>()

function notifyWorkbookListeners(changedTabId?: string) {
  for (const fn of workbookListeners) fn(changedTabId)
}

export function registerOpenWorkbook(workbook: OpenWorkbook): () => void {
  const prev = registry.get(workbook.tabId)
  if (prev) prev.unsub()
  const entry: RegistryEntry = {
    workbook,
    revision: workbook.engine.revision,
    unsub: () => {},
  }
  entry.unsub = workbook.engine.subscribe(() => {
    if (workbook.engine.revision !== entry.revision) {
      entry.revision = workbook.engine.revision
      notifyWorkbookListeners(workbook.tabId)
    }
  })
  registry.set(workbook.tabId, entry)
  notifyWorkbookListeners(workbook.tabId)
  return () => {
    const cur = registry.get(workbook.tabId)
    if (cur === entry) {
      cur.unsub()
      registry.delete(workbook.tabId)
      notifyWorkbookListeners()
    }
  }
}

export function updateOpenWorkbookMeta(tabId: string, name: string, path: string | null) {
  const entry = registry.get(tabId)
  if (!entry) return
  entry.workbook = { ...entry.workbook, name, path }
  notifyWorkbookListeners()
}

export function listOpenWorkbooks(): OpenWorkbook[] {
  return [...registry.values()].map((e) => e.workbook)
}

export function subscribeOpenWorkbooks(fn: (changedTabId?: string) => void): () => void {
  workbookListeners.add(fn)
  return () => {
    workbookListeners.delete(fn)
  }
}

export function findOpenWorkbook(link: Pick<ExcelLink, 'workbookPath' | 'workbookTabId' | 'workbookName'>): OpenWorkbook | null {
  const all = listOpenWorkbooks()
  if (link.workbookPath) {
    const byPath = all.find((w) => w.path === link.workbookPath)
    if (byPath) return byPath
    if (link.workbookTabId) {
      const byTab = all.find((w) => w.tabId === link.workbookTabId && w.path === link.workbookPath)
      if (byTab) return byTab
    }
    return null
  }
  if (link.workbookTabId) {
    const byTab = all.find((w) => w.tabId === link.workbookTabId)
    if (byTab) return byTab
  }
  return all.find((w) => !w.path && w.name === link.workbookName) ?? all.find((w) => w.name === link.workbookName) ?? null
}

// ---- Snapshot extraction (live workbook or disk fallback) ----

export interface ResolvedLinkData {
  kind: 'range' | 'chart'
  range?: RangeSnapshot
  chart?: { bytes: Uint8Array; width: number; height: number; title: string }
  resolvedSheet: string
  resolvedRange?: string
}

async function withWorkbookEngine<T>(
  link: Pick<ExcelLink, 'workbookPath' | 'workbookTabId' | 'workbookName'>,
  fn: (engine: SheetsEngine) => Promise<T>,
): Promise<T | null> {
  const open = findOpenWorkbook(link)
  if (open) return fn(open.engine)
  if (!link.workbookPath) return null
  try {
    const [bytes, { SheetsEngine }] = await Promise.all([readFile(link.workbookPath), import('../engine/sheets/engine')])
    const engine = await SheetsEngine.open(bytes, link.workbookName)
    try {
      return await fn(engine)
    } finally {
      engine.dispose()
    }
  } catch {
    return null
  }
}

function findChartOnSheet(engine: SheetsEngine, sheetIdx: number, chartIndex?: number, chartTitle?: string): ChartView | null {
  const charts = engine.chartsOf(sheetIdx)
  if (!charts.length) return null
  if (chartTitle) {
    if (chartIndex != null && charts[chartIndex]?.title === chartTitle) return charts[chartIndex]
    return charts.find((c) => c.title === chartTitle) ?? null
  }
  if (chartIndex != null) return charts[chartIndex] ?? null
  return charts[0] ?? null
}

export async function resolveExcelLink(link: ExcelLink): Promise<ResolvedLinkData | null> {
  return withWorkbookEngine(link, async (engine) => {
    const sheetIdx = engine.sheets.findIndex((s) => s.name === link.sheet)
    if (sheetIdx < 0) return null
    const resolvedSheet = engine.sheets[sheetIdx].name
    if (link.kind === 'range') {
      const snap = engine.rangeSnapshot(sheetIdx, link.range || 'A1')
      if (!snap || !snap.rows.length) return null
      return { kind: 'range', range: snap, resolvedSheet: snap.sheet, resolvedRange: snap.range }
    }
    const chart = findChartOnSheet(engine, sheetIdx, link.chartIndex, link.chartTitle)
    if (!chart) return null
    const { renderChartToPng } = await import('./chartImage')
    const rendered = await renderChartToPng(chart)
    return {
      kind: 'chart',
      chart: { ...rendered, title: chart.title ?? link.chartTitle ?? 'Linked Chart' },
      resolvedSheet,
    }
  })
}

// ---- OOXML zip persistence (`writan/excel-links.json`) ----

const LINK_ENTRY_BYTES = new TextEncoder().encode(EXCEL_LINKS_PART)

/**
 * Fast central-directory check for `EXCEL_LINKS_PART` before loading JSZip.
 * Returns `true`/`false` when definitive, or `null` for ZIP64 / unusual archives to fall back to JSZip.
 */
function hasZipEntry(bytes: Uint8Array, nameBytes: Uint8Array): boolean | null {
  if (bytes.length < 22 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) return null
  const searchStart = Math.max(0, bytes.length - 65558)
  let eocd = -1
  for (let i = bytes.length - 22; i >= searchStart; i--) {
    if (bytes[i] === 0x50 && bytes[i + 1] === 0x4b && bytes[i + 2] === 0x05 && bytes[i + 3] === 0x06) {
      eocd = i
      break
    }
  }
  if (eocd === -1) return null
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const count = dv.getUint16(eocd + 10, true)
  const cdSize = dv.getUint32(eocd + 12, true)
  const cdOffset = dv.getUint32(eocd + 16, true)
  if (count === 0xffff || cdSize === 0xffffffff || cdOffset === 0xffffffff || cdOffset + cdSize > bytes.length) return null
  let pos = cdOffset
  for (let idx = 0; idx < count && pos + 46 <= bytes.length; idx++) {
    if (dv.getUint32(pos, true) !== 0x02014b50) return null
    const nameLen = dv.getUint16(pos + 28, true)
    const extraLen = dv.getUint16(pos + 30, true)
    const commentLen = dv.getUint16(pos + 32, true)
    if (pos + 46 + nameLen > bytes.length) return null
    if (nameLen === nameBytes.length) {
      let match = true
      for (let j = 0; j < nameLen; j++) {
        if (bytes[pos + 46 + j] !== nameBytes[j]) {
          match = false
          break
        }
      }
      if (match) return true
    }
    pos += 46 + nameLen + extraLen + commentLen
  }
  return false
}

async function readManifest(bytes: Uint8Array | null): Promise<{ links: ExcelLink[]; text: TextLink[] }> {
  const empty = { links: [], text: [] }
  if (!bytes || bytes.length < 4 || hasZipEntry(bytes, LINK_ENTRY_BYTES) === false) return empty
  try {
    const { default: JSZip } = await import('jszip')
    const zip = await JSZip.loadAsync(bytes)
    const file = zip.file(EXCEL_LINKS_PART)
    if (!file) return empty
    const parsed = JSON.parse(await file.async('string')) as { links?: ExcelLink[]; text?: unknown[] }
    return {
      links: Array.isArray(parsed?.links) ? parsed.links.filter(l => l && typeof l.id === 'string' && (l.kind === 'range' || l.kind === 'chart')) : [],
      text: Array.isArray(parsed?.text) ? parsed.text.filter(validLink) : [],
    }
  } catch {
    return empty
  }
}

async function writeExcelLinks(bytes: Uint8Array, links: ExcelLink[], text: TextLink[]): Promise<Uint8Array> {
  if (!links.length && !text.length && hasZipEntry(bytes, LINK_ENTRY_BYTES) === false) return bytes
  const { default: JSZip } = await import('jszip')
  const zip = await JSZip.loadAsync(bytes)
  const existing = zip.file(EXCEL_LINKS_PART)
  if (!links.length && !text.length) {
    if (!existing) return bytes
    zip.remove(EXCEL_LINKS_PART)
    return zip.generateAsync({ type: 'uint8array', compression: 'DEFLATE' })
  }
  // A tab is only meaningful in the session that created it.
  const savedText = text.map(link => ({ ...link, tab: undefined }))
  zip.file(EXCEL_LINKS_PART, JSON.stringify({ version: 1, links, text: savedText }, null, 2))
  // Ensure [Content_Types].xml declares .json so Microsoft Office opens the package without repair prompts.
  const ctFile = zip.file('[Content_Types].xml')
  if (ctFile) {
    const ct = await ctFile.async('string')
    if (!/Extension\s*=\s*"json"/i.test(ct)) {
      const updated = ct.replace(
        /(<Types\b[^>]*>)/,
        '$1<Default Extension="json" ContentType="application/json"/>',
      )
      zip.file('[Content_Types].xml', updated)
    }
  }
  return zip.generateAsync({ type: 'uint8array', compression: 'DEFLATE' })
}

// ---- Shared React hook for Word and Slides editors ----

export interface LinkedDocumentTarget {
  editor: TextEditor
  insertLinkedTable(tag: string, rows: RangeCellSnapshot[][], name: string): void
  updateLinkedTable(tag: string, rows: RangeCellSnapshot[][]): boolean
  insertLinkedImage(tag: string, bytes: Uint8Array, contentType: string, width: number, height: number, name: string): void
  updateLinkedImage(tag: string, bytes: Uint8Array, contentType: string): boolean
  clearLinkTag(tag: string): boolean
  linkedTags(): string[]
}

export interface ExcelLinksController {
  prose: ReturnType<typeof useLivingText>
  links: ExcelLink[]
  openWorkbooks: OpenWorkbook[]
  updating: boolean
  insertRange(source: { workbook: OpenWorkbook; sheet: string; range: string; autoUpdate?: boolean }): Promise<ExcelLink | null>
  insertChart(source: { workbook: OpenWorkbook; sheet: string; chartIndex: number; autoUpdate?: boolean }): Promise<ExcelLink | null>
  insertFromClipboard(clip: ExcelClipboardLink): Promise<ExcelLink | null>
  updateLink(id: string): Promise<boolean>
  updateAll(): Promise<number>
  unlink(id: string): void
  setAutoUpdate(id: string, autoUpdate: boolean): void
  getByTag(tag: string | null | undefined): ExcelLink | null
  writeToBytes(bytes: Uint8Array): Promise<Uint8Array>
}

function makeLinkId(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
}

export function useExcelLinks(
  target: LinkedDocumentTarget | null,
  tab: DocTab,
  onMutated?: () => void,
  loadKey?: number,
): ExcelLinksController {
  const [links, setLinks] = useState<ExcelLink[]>([])
  const [openWorkbooks, setOpenWorkbooks] = useState<OpenWorkbook[]>(() => listOpenWorkbooks())
  const initialBytes = tab.bytes
  const prose = useLivingText(tab, target?.editor ?? null, openWorkbooks, onMutated)
  const [updating, setUpdating] = useState(false)
  const linksRef = useRef<ExcelLink[]>([])
  const unlinkedHistoryRef = useRef<Map<string, ExcelLink>>(new Map())
  const targetRef = useRef<LinkedDocumentTarget | null>(target)
  const onMutatedRef = useRef(onMutated)
  linksRef.current = links
  targetRef.current = target
  onMutatedRef.current = onMutated

  // Load persisted links from the opened file bytes.
  const dep = loadKey ?? initialBytes
  useEffect(() => {
    let dead = false
    prose.reset()
    readManifest(initialBytes).then((loaded) => {
      if (dead) return
      setLinks(loaded.links)
      prose.load(loaded.text)
    })
    return () => {
      dead = true
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dep])

  const applyResolved = useCallback((link: ExcelLink, data: ResolvedLinkData): boolean => {
    const t = targetRef.current
    if (!t) return false
    const tag = linkTagFor(link.id)
    if (data.kind === 'range' && data.range) {
      return t.updateLinkedTable(tag, data.range.rows)
    }
    if (data.kind === 'chart' && data.chart) {
      return t.updateLinkedImage(tag, data.chart.bytes, 'image/png')
    }
    return false
  }, [])

  const updateLink = useCallback(
    async (id: string): Promise<boolean> => {
      const link = linksRef.current.find((l) => l.id === id)
      if (!link || !targetRef.current) return false
      setUpdating(true)
      try {
        const resolved = await resolveExcelLink(link)
        if (!resolved) return false
        const ok = applyResolved(link, resolved)
        if (ok) {
          const now = Date.now()
          setLinks((prev) =>
            prev.map((l) =>
              l.id === id
                ? { ...l, lastUpdatedAt: now, sheet: resolved.resolvedSheet, range: resolved.resolvedRange ?? l.range }
                : l,
            ),
          )
          onMutatedRef.current?.()
        }
        return ok
      } finally {
        setUpdating(false)
      }
    },
    [applyResolved],
  )

  const syncRestoredLinks = useCallback((): ExcelLink[] => {
    const t = targetRef.current
    if (!t || unlinkedHistoryRef.current.size === 0) return linksRef.current
    const presentTags = new Set(t.linkedTags())
    const restored: ExcelLink[] = []
    for (const [id, link] of unlinkedHistoryRef.current.entries()) {
      if (presentTags.has(linkTagFor(id))) {
        restored.push(link)
        unlinkedHistoryRef.current.delete(id)
      }
    }
    if (!restored.length) return linksRef.current
    const existingIds = new Set(linksRef.current.map((l) => l.id))
    const merged = [...linksRef.current, ...restored.filter((l) => !existingIds.has(l.id))]
    linksRef.current = merged
    setLinks(merged)
    return merged
  }, [])

  const updateAll = useCallback(async (): Promise<number> => {
    const currentLinks = syncRestoredLinks()
    if (!targetRef.current || !currentLinks.length) return 0
    setUpdating(true)
    let count = 0
    try {
      const presentTags = new Set(targetRef.current.linkedTags())
      const activeLinks = currentLinks.filter((l) => presentTags.has(linkTagFor(l.id)))
      const updates = new Map<string, { now: number; sheet: string; range?: string }>()
      for (const link of activeLinks) {
        const resolved = await resolveExcelLink(link)
        if (resolved && applyResolved(link, resolved)) {
          count++
          updates.set(link.id, { now: Date.now(), sheet: resolved.resolvedSheet, range: resolved.resolvedRange })
        }
      }
      if (updates.size > 0 || activeLinks.length !== linksRef.current.length) {
        setLinks((prev) =>
          prev
            .filter((l) => presentTags.has(linkTagFor(l.id)))
            .map((l) => {
              const u = updates.get(l.id)
              return u ? { ...l, lastUpdatedAt: u.now, sheet: u.sheet, range: u.range ?? l.range } : l
            }),
        )
        if (count > 0) onMutatedRef.current?.()
      }
      return count
    } finally {
      setUpdating(false)
    }
  }, [applyResolved])

  // Subscribe to open workbook changes and auto-update matching links (debounced 120ms).
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null
    const pendingTabs = new Set<string>()
    const flush = async () => {
      timer = null
      prose.refresh(listOpenWorkbooks())
      const tabs = [...pendingTabs]
      pendingTabs.clear()
      const t = targetRef.current
      const currentLinks = syncRestoredLinks()
      if (!t || !currentLinks.length) return
      const matching = currentLinks.filter((l) => {
        if (!l.autoUpdate) return false
        const open = findOpenWorkbook(l)
        return open != null && (tabs.length === 0 || tabs.includes(open.tabId))
      })
      if (!matching.length) return
      let changed = false
      const updated = new Map<string, number>()
      for (const link of matching) {
        const resolved = await resolveExcelLink(link)
        if (resolved && applyResolved(link, resolved)) {
          changed = true
          updated.set(link.id, Date.now())
        }
      }
      if (changed) {
        setLinks((prev) => prev.map((l) => (updated.has(l.id) ? { ...l, lastUpdatedAt: updated.get(l.id)! } : l)))
        onMutatedRef.current?.()
      }
    }
    const unsub = subscribeOpenWorkbooks((changedTabId) => {
      const next = listOpenWorkbooks()
      setOpenWorkbooks((prev) => {
        if (prev.length === next.length && prev.every((w, i) => w.tabId === next[i].tabId && w.name === next[i].name && w.path === next[i].path && w.engine === next[i].engine)) return prev
        return next
      })
      if (changedTabId) {
        pendingTabs.add(changedTabId)
        if (timer) clearTimeout(timer)
        timer = setTimeout(() => {
          void flush()
        }, 120)
      }
    })
    return () => {
      unsub()
      if (timer) clearTimeout(timer)
    }
  }, [applyResolved])

  const insertRange = useCallback(
    async ({
      workbook,
      sheet,
      range,
      autoUpdate = true,
    }: {
      workbook: OpenWorkbook
      sheet: string
      range: string
      autoUpdate?: boolean
    }): Promise<ExcelLink | null> => {
      const t = targetRef.current
      if (!t) return null
      const sheetIdx = Math.max(
        0,
        workbook.engine.sheets.findIndex((s) => s.name === sheet),
      )
      const snap = workbook.engine.rangeSnapshot(sheetIdx, range)
      if (!snap || !snap.rows.length) return null
      const id = makeLinkId()
      const link: ExcelLink = {
        id,
        kind: 'range',
        workbookName: workbook.name,
        workbookPath: workbook.path,
        workbookTabId: workbook.tabId,
        sheet: snap.sheet,
        range: snap.range,
        autoUpdate,
        lastUpdatedAt: Date.now(),
      }
      t.insertLinkedTable(linkTagFor(id), snap.rows, `${workbook.name} · ${snap.sheet}!${snap.range}`)
      setLinks((prev) => [...prev, link])
      onMutatedRef.current?.()
      return link
    },
    [],
  )

  const insertChart = useCallback(
    async ({
      workbook,
      sheet,
      chartIndex,
      autoUpdate = true,
    }: {
      workbook: OpenWorkbook
      sheet: string
      chartIndex: number
      autoUpdate?: boolean
    }): Promise<ExcelLink | null> => {
      const t = targetRef.current
      if (!t) return null
      const sheetIdx = Math.max(
        0,
        workbook.engine.sheets.findIndex((s) => s.name === sheet),
      )
      const chart = workbook.engine.chartsOf(sheetIdx)[chartIndex]
      if (!chart) return null
      const { renderChartToPng } = await import('./chartImage')
    const rendered = await renderChartToPng(chart)
      const id = makeLinkId()
      const displayTitle = chart.title || `Chart ${chartIndex + 1}`
      const link: ExcelLink = {
        id,
        kind: 'chart',
        workbookName: workbook.name,
        workbookPath: workbook.path,
        workbookTabId: workbook.tabId,
        sheet: workbook.engine.sheets[sheetIdx]?.name ?? sheet,
        chartIndex,
        chartTitle: chart.title || undefined,
        autoUpdate,
        lastUpdatedAt: Date.now(),
      }
      t.insertLinkedImage(
        linkTagFor(id),
        rendered.bytes,
        'image/png',
        rendered.width,
        rendered.height,
        `${workbook.name} · ${displayTitle}`,
      )
      setLinks((prev) => [...prev, link])
      onMutatedRef.current?.()
      return link
    },
    [],
  )

  const insertFromClipboard = useCallback(
    async (clip: ExcelClipboardLink): Promise<ExcelLink | null> => {
      const wb = findOpenWorkbook(clip)
      if (!wb) return null
      return insertRange({ workbook: wb, sheet: clip.sheet, range: clip.range, autoUpdate: true })
    },
    [insertRange],
  )

  const unlink = useCallback((id: string) => {
    const existing = linksRef.current.find((l) => l.id === id)
    if (existing) unlinkedHistoryRef.current.set(id, existing)
    targetRef.current?.clearLinkTag(linkTagFor(id))
    setLinks((prev) => prev.filter((l) => l.id !== id))
    onMutatedRef.current?.()
  }, [])

  const setAutoUpdate = useCallback((id: string, autoUpdate: boolean) => {
    setLinks((prev) => prev.map((l) => (l.id === id ? { ...l, autoUpdate } : l)))
    onMutatedRef.current?.()
  }, [])

  const getByTag = useCallback((tag: string | null | undefined): ExcelLink | null => {
    const id = linkIdFromTag(tag)
    if (!id) return null
    const found = linksRef.current.find((l) => l.id === id)
    if (found) return found
    const restored = unlinkedHistoryRef.current.get(id)
    if (restored) {
      syncRestoredLinks()
      return restored
    }
    return null
  }, [syncRestoredLinks])

  const writeToBytes = useCallback(async (bytes: Uint8Array): Promise<Uint8Array> => {
    const t = targetRef.current
    const current = syncRestoredLinks()
    if (!t) return writeExcelLinks(bytes, current, prose.snapshot())
    const liveTags = new Set(t.linkedTags())
    const kept = current.filter((l) => liveTags.has(linkTagFor(l.id)))
    return writeExcelLinks(bytes, kept, prose.snapshot())
  }, [syncRestoredLinks])

  return {
    prose,
    links,
    openWorkbooks,
    updating,
    insertRange,
    insertChart,
    insertFromClipboard,
    updateLink,
    updateAll,
    unlink,
    setAutoUpdate,
    getByTag,
    writeToBytes,
  }
}
