import { useCallback, useEffect, useRef, useState } from 'react'
import type { RangeCellSnapshot, RangeSnapshot, SheetsEngine } from '../engine/sheets/engine'
import { columnName } from '../lib/columnName'
import { isProtected } from '../lib/officeTypes'
import { CANT_LOAD, pathExists, readFile, showMessage } from '../lib/platform'
import { isKeptOut } from '../state/keptOut'
import { useWorkspace } from '../state/workspace'
import { findLinkedChart, type LinkedChart, rememberChart } from './findChart'

export const EXCEL_LINK_PREFIX = 'writan:excel-link:'
export const EXCEL_LINKS_PART = 'writan/excel-links.json'
export const EXCEL_LINK_CLIPBOARD = 'application/x-writan-excel-link'

/** The most rows and columns of a linked range that are shown (`range_snapshot` in the engine). */
const [MOST_ROWS, MOST_COLS] = [200, 63]

export interface ExcelLink extends LinkedChart {
  id: string
  kind: 'range' | 'chart'
  workbookName: string
  workbookPath: string | null
  workbookTabId?: string
  sheet: string
  range?: string
  /** How many rows and columns `range` has, when that's more than are shown. */
  cut?: [number, number]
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

/** What a link to a range with this many rows and columns leaves out. */
export function cutNote([rows, cols]: [number, number]): string {
  const part = (n: number, most: number, what: string) => (n > most ? [`${most} of ${n.toLocaleString()} ${what}`] : [])
  return `Shows only the first ${[...part(rows, MOST_ROWS, 'rows'), ...part(cols, MOST_COLS, 'columns')].join(' and ')}.`
}

export function linkLabel(link: ExcelLink): string {
  if (link.kind === 'range') return `${link.sheet}!${link.range ?? 'A1'}`
  return link.chartTitle || `Chart ${(link.chartIndex ?? 0) + 1}`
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
  chart?: { bytes: Uint8Array; width: number; height: number; is: LinkedChart }
  resolvedSheet: string
}

/** Why a link can't be updated, to show. */
class LinkProblem extends Error {}

const AGAIN = 'Unlink it and link it again.'

async function withWorkbookEngine<T>(
  link: Pick<ExcelLink, 'workbookPath' | 'workbookTabId' | 'workbookName'>,
  fn: (engine: SheetsEngine) => Promise<T>,
): Promise<T> {
  const open = findOpenWorkbook(link)
  if (open) return fn(open.engine)
  const name = `“${link.workbookName}”`
  if (!link.workbookPath) throw new LinkProblem(`${name} isn’t open, and it wasn’t saved yet when this was linked. If you saved it since, open it, then unlink this and link it again.`)
  let bytes: Uint8Array
  try {
    bytes = await readFile(link.workbookPath)
  } catch (err) {
    if (!(await pathExists(link.workbookPath).catch(() => true))) throw new LinkProblem(`${name} isn’t at ${link.workbookPath} anymore. If it was moved or renamed, open it where it is now, then unlink this and link it again.`)
    throw err
  }
  if (isProtected(bytes)) throw new LinkProblem(`${name} has a password. Open it in Writan first.`)
  const { SheetsEngine } = await import('../engine/sheets/engine')
  const engine = await SheetsEngine.open(bytes, link.workbookName)
  try {
    return await fn(engine)
  } finally {
    engine.dispose()
  }
}

/** Why a link in tab `into` doesn't update by itself: agents are kept out of the workbook it's `from` and not of that
 * document, so they'd read there what's typed in the workbook. That can have closed since. */
function keptApart(link: ExcelLink, from: OpenWorkbook, into: string): string | null {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === into)
  if (!isKeptOut({ id: from.tabId, path: from.path }) || !tab || isKeptOut(tab)) return null
  return `Agents aren’t let into “${link.workbookName}”, but are into this document, so this updates only when you update it.`
}

/** What a link shows now, or why that can't be had. */
export async function resolveExcelLink(link: ExcelLink): Promise<ResolvedLinkData | { problem: string }> {
  try {
    return await withWorkbookEngine(link, async (engine): Promise<ResolvedLinkData> => {
      await engine.ensureEvaluated()
      const sheetIdx = engine.sheets.findIndex((s) => s.name === link.sheet)
      if (sheetIdx < 0) throw new LinkProblem(`“${link.workbookName}” has no sheet called “${link.sheet}” anymore. If it was renamed, unlink this and link it again.`)
      if (link.kind === 'range') {
        const snap = engine.rangeSnapshot(sheetIdx, link.range || 'A1')
        if (!snap || !snap.rows.length) throw new LinkProblem(`${linkLabel(link)} isn’t a range Writan can read. ${AGAIN}`)
        return { kind: 'range', range: snap, resolvedSheet: snap.sheet }
      }
      if (!engine.commandsHere && engine.doc.chartsRevision(sheetIdx) !== 0) await engine.loadCommands()
      // All read before the first wait, during which an open workbook can change.
      const [known, charts] = [engine.knownCharts(sheetIdx), engine.chartsOf(sheetIdx)]
      const at = findLinkedChart(known, link)
      if (at === null) throw new LinkProblem(`Writan can’t find the chart “${linkLabel(link)}” on “${link.sheet}”. It was deleted, or changed so much that it isn’t clear which one it is. ${AGAIN}`)
      const { renderChartToPng } = await import('./chartImage')
      const rendered = await renderChartToPng(charts[at])
      return { kind: 'chart', chart: { ...rendered, is: rememberChart(known[at], at) }, resolvedSheet: link.sheet }
    })
  } catch (err) {
    const why = err instanceof Error ? err.message : String(err)
    return { problem: err instanceof LinkProblem ? why : `“${link.workbookName}” couldn’t be read: ${why}` }
  }
}

/** What changes in a link once the document shows `data`. */
const shown = (data: ResolvedLinkData): Partial<ExcelLink> => ({
  lastUpdatedAt: Date.now(),
  sheet: data.resolvedSheet,
  ...(data.range && { range: data.range.range, cut: data.range.cut }),
  ...data.chart?.is,
})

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

export async function readExcelLinks(bytes: Uint8Array | null): Promise<ExcelLink[]> {
  if (!bytes || bytes.length < 4) return []
  if (hasZipEntry(bytes, LINK_ENTRY_BYTES) === false) return []
  try {
    const { default: JSZip } = await import('jszip')
    const zip = await JSZip.loadAsync(bytes)
    const file = zip.file(EXCEL_LINKS_PART)
    if (!file) return []
    const parsed = JSON.parse(await file.async('string')) as { version?: number; links?: ExcelLink[] }
    if (!Array.isArray(parsed?.links)) return []
    return parsed.links.filter((l) => l && typeof l.id === 'string' && (l.kind === 'range' || l.kind === 'chart'))
  } catch {
    return []
  }
}

export async function writeExcelLinks(bytes: Uint8Array, links: ExcelLink[]): Promise<Uint8Array> {
  if (!links.length && hasZipEntry(bytes, LINK_ENTRY_BYTES) === false) return bytes
  const { default: JSZip } = await import('jszip')
  const zip = await JSZip.loadAsync(bytes)
  const existing = zip.file(EXCEL_LINKS_PART)
  if (!links.length) {
    if (!existing) return bytes
    zip.remove(EXCEL_LINKS_PART)
    return zip.generateAsync({ type: 'uint8array', compression: 'DEFLATE' })
  }
  // Strip runtime-only workbookTabId before persisting? Keep workbookPath & workbookName;
  // tabId is harmless and ignored on fresh sessions where tab ids differ.
  zip.file(EXCEL_LINKS_PART, JSON.stringify({ version: 1, links }, null, 2))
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
  insertLinkedTable(tag: string, rows: RangeCellSnapshot[][], name: string): void
  updateLinkedTable(tag: string, rows: RangeCellSnapshot[][]): boolean
  insertLinkedImage(tag: string, bytes: Uint8Array, contentType: string, width: number, height: number, name: string): void
  updateLinkedImage(tag: string, bytes: Uint8Array, contentType: string): boolean | Promise<boolean>
  clearLinkTag(tag: string): boolean
  linkedTags(): string[]
  /** Hears about every change to the document. */
  subscribe(f: () => void): () => void
}

export interface ExcelLinksController {
  links: ExcelLink[]
  /** Why each link that couldn't update last time didn't, by its id. */
  problems: ReadonlyMap<string, string>
  openWorkbooks: OpenWorkbook[]
  updating: boolean
  insertRange(source: { workbook: OpenWorkbook; sheet: string; range: string; autoUpdate?: boolean }): Promise<ExcelLink | null>
  insertChart(source: { workbook: OpenWorkbook; sheet: string; chartIndex: number; autoUpdate?: boolean }): Promise<ExcelLink | null>
  insertFromClipboard(clip: ExcelClipboardLink): Promise<ExcelLink | null>
  /** Both say why when they can't, in a dialog. */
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
  initialBytes: Uint8Array | null,
  onMutated: (() => void) | undefined,
  loadKey: number | undefined,
  tabId: string,
): ExcelLinksController {
  const [links, setLinks] = useState<ExcelLink[]>([])
  const [problems, setProblems] = useState<ReadonlyMap<string, string>>(new Map())
  const [openWorkbooks, setOpenWorkbooks] = useState<OpenWorkbook[]>(() => listOpenWorkbooks())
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
    readExcelLinks(initialBytes).then((loaded) => {
      if (dead) return
      setLinks(loaded)
    })
    return () => {
      dead = true
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dep])

  /** Puts what a link shows now in the document. What changes in the link then, or why it can't be updated. `from`: the open workbook whose change brings this, when nobody asked for it. */
  const put = useCallback(async (link: ExcelLink, from?: OpenWorkbook): Promise<{ now: Partial<ExcelLink> } | { problem: string }> => {
    const tag = linkTagFor(link.id)
    const gone = { problem: `The linked ${link.kind === 'range' ? 'table' : 'picture'} isn’t in this document anymore.` }
    if (!targetRef.current?.linkedTags().includes(tag)) return gone
    const data = await resolveExcelLink(link)
    if ('problem' in data) return data
    const apart = from && keptApart(link, from, tabId)
    if (apart) return { problem: apart }
    const t = targetRef.current
    try {
      const done = data.range ? t?.updateLinkedTable(tag, data.range.rows) : data.chart && (await t?.updateLinkedImage(tag, data.chart.bytes, 'image/png'))
      return done ? { now: shown(data) } : gone
    } catch {
      return { problem: `Writan couldn’t load what it needs to update this. ${CANT_LOAD}` }
    }
  }, [tabId])

  /** [`put`], which the link then says the outcome of. */
  const refresh = useCallback(async (link: ExcelLink, from?: OpenWorkbook) => {
    const out = await put(link, from)
    // Undo can bring back one that's gone, with nothing wrong with it.
    if (!targetRef.current?.linkedTags().includes(linkTagFor(link.id))) return out
    const problem = 'problem' in out ? out.problem : undefined
    setProblems((prev) => {
      if (prev.get(link.id) === problem) return prev
      const next = new Map(prev)
      if (problem) next.set(link.id, problem)
      else next.delete(link.id)
      return next
    })
    return out
  }, [put])

  const updateLink = useCallback(
    async (id: string): Promise<boolean> => {
      const link = linksRef.current.find((l) => l.id === id)
      if (!link || !targetRef.current) return false
      setUpdating(true)
      try {
        const out = await refresh(link)
        if ('problem' in out) {
          void showMessage(out.problem, 'Can’t update this link')
          return false
        }
        setLinks((prev) => prev.map((l) => (l.id === id ? { ...l, ...out.now } : l)))
        onMutatedRef.current?.()
        return true
      } finally {
        setUpdating(false)
      }
    },
    [refresh],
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

  // Undo can bring back what a link was on without selecting it, and the list has to show it again.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const stop = target?.subscribe(() => {
      if (!unlinkedHistoryRef.current.size) return
      clearTimeout(timer)
      timer = setTimeout(syncRestoredLinks, 120)
    })
    return () => {
      stop?.()
      clearTimeout(timer)
    }
  }, [target, syncRestoredLinks])

  const updateAll = useCallback(async (): Promise<number> => {
    const currentLinks = syncRestoredLinks()
    if (!targetRef.current || !currentLinks.length) return 0
    setUpdating(true)
    try {
      const presentTags = new Set(targetRef.current.linkedTags())
      const updates = new Map<string, Partial<ExcelLink>>()
      const problems: string[] = []
      for (const link of currentLinks) {
        const out = await refresh(link)
        if ('problem' in out) problems.push(`${linkLabel(link)}: ${out.problem}`)
        else updates.set(link.id, out.now)
      }
      const gone = new Map(currentLinks.filter((l) => !presentTags.has(linkTagFor(l.id))).map((l) => [l.id, l]))
      // Undo can still bring back what they were on.
      for (const [id, link] of gone) unlinkedHistoryRef.current.set(id, link)
      if (updates.size > 0 || gone.size > 0) {
        setLinks((prev) => prev.filter((l) => !gone.has(l.id)).map((l) => ({ ...l, ...updates.get(l.id) })))
        if (updates.size > 0) onMutatedRef.current?.()
      }
      if (problems.length) void showMessage(problems.join('\n'), problems.length > 1 ? 'Can’t update these links' : 'Can’t update this link')
      return updates.size
    } finally {
      setUpdating(false)
    }
  }, [refresh, syncRestoredLinks])

  // Subscribe to open workbook changes and auto-update matching links (debounced 120ms).
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null
    const pendingTabs = new Set<string>()
    const flush = async () => {
      timer = null
      const tabs = [...pendingTabs]
      pendingTabs.clear()
      const t = targetRef.current
      const currentLinks = syncRestoredLinks()
      if (!t || !currentLinks.length) return
      const matching = currentLinks.flatMap((link) => {
        const open = link.autoUpdate ? findOpenWorkbook(link) : null
        return open && (tabs.length === 0 || tabs.includes(open.tabId)) ? [{ link, open }] : []
      })
      if (!matching.length) return
      const updates = new Map<string, Partial<ExcelLink>>()
      for (const { link, open } of matching) {
        const out = await refresh(link, open)
        if ('now' in out) updates.set(link.id, out.now)
      }
      if (updates.size) {
        setLinks((prev) => prev.map((l) => ({ ...l, ...updates.get(l.id) })))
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
  }, [refresh, syncRestoredLinks])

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
        cut: snap.cut,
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
      // All read before the first wait, during which the workbook can change.
      const chart = workbook.engine.chartsOf(sheetIdx)[chartIndex]
      if (!chart) return null
      const is = rememberChart(workbook.engine.knownCharts(sheetIdx)[chartIndex], chartIndex)
      const sheetName = workbook.engine.sheets[sheetIdx].name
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
        sheet: sheetName,
        ...is,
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
    if (!t) return writeExcelLinks(bytes, current)
    const liveTags = new Set(t.linkedTags())
    const kept = current.filter((l) => liveTags.has(linkTagFor(l.id)))
    return writeExcelLinks(bytes, kept)
  }, [syncRestoredLinks])

  return {
    links,
    problems,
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
