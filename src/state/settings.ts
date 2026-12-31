import { create } from 'zustand'

export type AppIcon = 'dark' | 'blue' | 'light'

export interface AutosaveSettings {
  /** When false, nothing autosaves. Files still save with the Save command. */
  enabled: boolean
  /** Seconds to wait after the last edit before saving. */
  delay: number
  /** By kind id. A kind not listed here autosaves. */
  kinds: Record<string, boolean>
}

export type SidebarKind = 'docx' | 'pptx' | 'xlsx' | 'pdf' | 'md'

export interface InspectorBlockDef {
  id: string
  label: string
  /** What its heading and the inspector's menu say, when its label has to tell it from others in Settings. */
  title?: string
  /** Plain-word condition for blocks that only appear when a matching selection or feature is active. */
  when?: string
  /** Hidden until someone shows it: the rest of a tab fits the app's window as it first opens, without scrolling. */
  extra?: true
  /** The inspector's tab it's on, if not Edit. */
  tab?: 'document'
}

export interface SidebarConfig {
  /** Block ids in display order. */
  order: string[]
  /** Block ids hidden from the inspector. */
  hidden: string[]
}

/** Features still being tried out, on the Labs page. All start off. */
export interface LabsSettings {
  /** Converting a PDF to Word finds tables with the network in `lib/tableModel.bin`. */
  pdfTables: boolean
  /** The Office inspectors have an Edit and a Document tab, and other blocks. */
  tabbedSidebars: boolean
  /** The Office inspectors show the blocks a small model picks, on one page that doesn't scroll. */
  smartSidebar: boolean
}

export type SidebarsSettings = Record<SidebarKind, SidebarConfig>
/** The inspectors that Labs can give tabs. */
export type TabbedSidebarKind = 'docx' | 'pptx' | 'xlsx'
export type TabbedSidebarsSettings = Record<TabbedSidebarKind, SidebarConfig>

export const SIDEBAR_KINDS: readonly SidebarKind[] = ['docx', 'pptx', 'xlsx', 'pdf', 'md']

export type InspectorTabId = 'edit' | 'document'

/** The tabs of the Office inspectors. Edit is for what's in the document and what's selected, the other for the document itself. */
export const INSPECTOR_TABS: readonly { value: InspectorTabId; label: string }[] = [
  { value: 'edit', label: 'Edit' },
  { value: 'document', label: 'Document' },
]

export const INSPECTOR_BLOCKS: Record<SidebarKind, readonly InspectorBlockDef[]> = {
  docx: [
    { id: 'text', label: 'Text' },
    { id: 'paragraph', label: 'Paragraph' },
    { id: 'spacing', label: 'Indents and spacing', extra: true },
    { id: 'insert', label: 'Insert' },
    { id: 'references', label: 'References' },
    { id: 'header-footer', label: 'Header & footer', when: 'In a header or footer' },
    { id: 'equation', label: 'Equation', when: 'With an equation selected' },
    { id: 'image', label: 'Image and shape', when: 'With an image or shape selected' },
    { id: 'table', label: 'Table', when: 'In a table' },
    { id: 'comments', label: 'Comments' },
    { id: 'linked-excel', label: 'Linked Excel', when: 'With a link to a workbook' },
    { id: 'page', label: 'Page', extra: true },
    { id: 'check', label: 'Check', extra: true },
    { id: 'file', label: 'File', extra: true },
  ],
  pptx: [
    { id: 'insert', label: 'Insert' },
    { id: 'equation', label: 'Equation', when: 'With an equation selected' },
    { id: 'chart', label: 'Chart', when: 'With a chart selected' },
    { id: 'table', label: 'Table', when: 'With a table selected' },
    { id: 'text', label: 'Text', when: 'With text selected' },
    { id: 'fill', label: 'Fill & line', when: 'With a shape or text box selected' },
    { id: 'object', label: 'Object', when: 'With an object selected' },
    { id: 'link', label: 'Link', when: 'With one object selected' },
    { id: 'comments', label: 'Comments' },
    { id: 'animations', label: 'Animations', when: 'With an object selected, or on an animated slide' },
    { id: 'slide', label: 'Slide', when: 'With nothing selected' },
    { id: 'transition', label: 'Transition', when: 'With nothing selected' },
    { id: 'footers', label: 'Footers', when: 'With nothing selected', extra: true },
    { id: 'design', label: 'Design' },
    { id: 'size', label: 'Slide size', when: 'With nothing selected', extra: true },
    { id: 'linked-excel', label: 'Linked Excel', when: 'With a link to a workbook' },
    { id: 'present', label: 'Present', extra: true },
    { id: 'check', label: 'Check', extra: true },
  ],
  xlsx: [
    { id: 'pivot', label: 'PivotTable', when: 'With a PivotTable selected' },
    { id: 'sparklines', label: 'Sparklines', when: 'With a sparkline selected' },
    { id: 'cells', label: 'Cells' },
    { id: 'alignment', label: 'Alignment' },
    { id: 'comments', label: 'Comments' },
    { id: 'link', label: 'Link' },
    { id: 'sort-filter', label: 'Sort and filter' },
    { id: 'chart', label: 'Insert' },
    { id: 'chart-axes', label: 'Axis titles', when: 'With a chart selected' },
    { id: 'chart-series', label: 'Series', when: 'With a chart selected' },
    { id: 'table', label: 'Table' },
    { id: 'conditional', label: 'Conditional formatting', extra: true },
    { id: 'validation', label: 'Data validation', extra: true },
    { id: 'rows-columns', label: 'Rows and columns', extra: true },
    { id: 'page-setup', label: 'Page setup', extra: true },
    { id: 'sheet', label: 'Sheet', extra: true },
    { id: 'encoding', label: 'Text encoding', when: 'In a CSV file' },
    { id: 'check', label: 'Check', extra: true },
    { id: 'file', label: 'File', extra: true },
  ],
  pdf: [
    { id: 'annotate', label: 'Annotate' },
    { id: 'sign', label: 'Sign' },
    { id: 'form', label: 'Form', when: 'When a PDF has a form' },
    { id: 'attachments', label: 'Attached files', when: 'When a PDF has attached files' },
    { id: 'layers', label: 'Layers', when: 'When a PDF has layers' },
    { id: 'page', label: 'Page' },
    { id: 'edit', label: 'Edit' },
    { id: 'document', label: 'Document' },
  ],
  md: [
    { id: 'export', label: 'Export' },
  ],
}

/** The blocks they have with tabs. */
export const TABBED_BLOCKS: Record<TabbedSidebarKind, readonly InspectorBlockDef[]> = {
  docx: [
    { id: 'text', label: 'Text' },
    { id: 'text-more', label: 'Caps and letter spacing', extra: true },
    { id: 'image', label: 'Image and shape', when: 'With an image or shape selected' },
    { id: 'effects', label: 'Effects', when: 'With an image or shape selected', extra: true },
    { id: 'alt-text', label: 'Alt text for pictures', title: 'Alt text', when: 'With a picture selected' },
    { id: 'alt-shape', label: 'Alt text for shapes', title: 'Alt text', when: 'With a shape selected', extra: true },
    { id: 'paragraph', label: 'Paragraph' },
    { id: 'spacing', label: 'Indents and spacing', extra: true },
    { id: 'header-footer', label: 'Header & footer', when: 'In a header or footer' },
    { id: 'equation', label: 'Equation', when: 'With an equation selected' },
    { id: 'table', label: 'Table', when: 'In a table' },
    { id: 'table-more', label: 'Table options', when: 'In a table', extra: true },
    { id: 'alt-table', label: 'Alt text for tables', title: 'Alt text', when: 'In a table', extra: true },
    { id: 'insert', label: 'Insert' },
    { id: 'comments', label: 'Comments', when: 'With comments or tracked changes' },
    { id: 'linked-excel', label: 'Linked Excel', when: 'With a link to a workbook' },
    { id: 'page', label: 'Page', tab: 'document' },
    { id: 'restriction', label: 'Review', tab: 'document' },
    { id: 'references', label: 'References', tab: 'document' },
    { id: 'check', label: 'Check', tab: 'document' },
    { id: 'file', label: 'File', tab: 'document', extra: true },
  ],
  pptx: [
    { id: 'insert', label: 'Insert' },
    { id: 'equation', label: 'Equation', when: 'With an equation selected' },
    { id: 'chart', label: 'Chart', when: 'With a chart selected' },
    { id: 'table', label: 'Table', when: 'With a table selected' },
    { id: 'cells', label: 'Cells and borders', when: 'With a table selected', extra: true },
    { id: 'text', label: 'Text', when: 'With text selected' },
    { id: 'text-more', label: 'Spacing and columns', when: 'With text selected', extra: true },
    { id: 'fill', label: 'Fill & line', when: 'With a shape or text box selected' },
    { id: 'effects', label: 'Effects', when: 'With a shape or text box selected', extra: true },
    { id: 'object', label: 'Shape and position', when: 'With an object selected' },
    { id: 'link', label: 'Link', when: 'With one object selected', extra: true },
    { id: 'alt-text', label: 'Alt text for pictures', title: 'Alt text', when: 'With a picture selected' },
    { id: 'alt-shape', label: 'Alt text for other objects', title: 'Alt text', when: 'With another object selected', extra: true },
    { id: 'slide', label: 'Slide' },
    { id: 'footers', label: 'Footers' },
    { id: 'footers-more', label: 'Footer options', extra: true },
    { id: 'transition', label: 'Transition' },
    { id: 'animations', label: 'Animations', when: 'With an object selected, or on an animated slide' },
    { id: 'comments', label: 'Comments', when: 'On a slide with comments' },
    { id: 'linked-excel', label: 'Linked Excel', when: 'With a link to a workbook' },
    { id: 'design', label: 'Theme', tab: 'document' },
    { id: 'theme', label: 'Theme colors and layouts', tab: 'document' },
    { id: 'size', label: 'Slide size', tab: 'document' },
    { id: 'check', label: 'Check', tab: 'document' },
    { id: 'present', label: 'Present', tab: 'document', extra: true },
  ],
  xlsx: [
    { id: 'pivot', label: 'PivotTable', when: 'With a PivotTable selected' },
    { id: 'sparklines', label: 'Sparklines', when: 'With a sparkline selected' },
    { id: 'shape', label: 'Shape and picture', when: 'With a shape or picture selected' },
    { id: 'shape-text', label: 'Text', when: 'With a shape selected' },
    { id: 'fill', label: 'Fill & line', when: 'With a shape or picture selected' },
    { id: 'effects', label: 'Effects', when: 'With a shape or picture selected', extra: true },
    { id: 'cells', label: 'Cells' },
    { id: 'link', label: 'Link', when: 'In a cell with a link' },
    { id: 'comments', label: 'Comments', when: 'In a sheet with comments' },
    { id: 'rows-columns', label: 'Rows and columns' },
    { id: 'sort-filter', label: 'Data' },
    { id: 'table-more', label: 'Table options', when: 'In a table', extra: true },
    { id: 'alt-table', label: 'Alt text for tables', title: 'Alt text', when: 'In a table', extra: true },
    { id: 'chart', label: 'Insert' },
    { id: 'chart-type', label: 'Chart', when: 'With a chart selected' },
    { id: 'chart-axes', label: 'Axis titles', when: 'With a chart selected' },
    { id: 'chart-series', label: 'Series', when: 'With a chart selected' },
    { id: 'alt-text', label: 'Alt text for pictures and charts', title: 'Alt text', when: 'With a picture or chart selected' },
    { id: 'alt-shape', label: 'Alt text for shapes', title: 'Alt text', when: 'With a shape selected', extra: true },
    { id: 'encoding', label: 'Text encoding', when: 'In a CSV file' },
    { id: 'conditional', label: 'Conditional formatting', tab: 'document' },
    { id: 'validation', label: 'Data validation', tab: 'document' },
    { id: 'sheet', label: 'Sheet', tab: 'document' },
    { id: 'page-setup', label: 'Page setup', tab: 'document', extra: true },
    { id: 'check', label: 'Check', tab: 'document' },
    { id: 'file', label: 'File', tab: 'document', extra: true },
  ],
}

/** The type whose sidebar settings a document uses, or null for one with no inspector to change. */
export function sidebarKind(docKind: string | undefined): SidebarKind | null {
  if (docKind === 'csv') return 'xlsx'
  return SIDEBAR_KINDS.find((k) => k === docKind) ?? null
}

/** The blocks a type's inspector has, which are others once Labs gives it tabs. */
export function inspectorBlocks(kind: SidebarKind, tabbed: boolean): readonly InspectorBlockDef[] {
  return hasTabs(kind, tabbed) ? TABBED_BLOCKS[kind] : INSPECTOR_BLOCKS[kind]
}

const hasTabs = (kind: SidebarKind, tabbed: boolean): kind is TabbedSidebarKind => tabbed && kind in TABBED_BLOCKS

/** What someone chose for the inspector a type has now, with tabs or without. */
export function sidebarOf({ labs, sidebars, tabbedSidebars }: Settings, kind: SidebarKind): SidebarConfig {
  return (hasTabs(kind, labs.tabbedSidebars) && tabbedSidebars?.[kind]) || sidebars[kind]
}

export function isDefaultSidebar(blocks: readonly InspectorBlockDef[], config: SidebarConfig): boolean {
  return blocks.every((b, i) => b.id === config.order[i] && !!b.extra === config.hidden.includes(b.id))
}

export function defaultSidebar(blocks: readonly InspectorBlockDef[]): SidebarConfig {
  return { order: blocks.map((b) => b.id), hidden: blocks.filter((b) => b.extra).map((b) => b.id) }
}

function validateSidebar(blocks: readonly InspectorBlockDef[], raw: unknown): SidebarConfig {
  const defaults = blocks.map((b) => b.id)
  if (!isRecord(raw)) return defaultSidebar(blocks)
  const known = new Set(defaults)
  const seen = new Set<string>()
  const order: string[] = []
  if (Array.isArray(raw.order)) {
    for (const id of raw.order) {
      if (typeof id === 'string' && known.has(id) && !seen.has(id)) {
        seen.add(id)
        order.push(id)
      }
    }
  }
  const added = Array.isArray(raw.order) ? blocks.filter((b) => b.extra && !seen.has(b.id)).map((b) => b.id) : []
  // One that's new since goes after the one it's after by default.
  defaults.forEach((id, i) => {
    if (!seen.has(id)) order.splice(i ? order.indexOf(defaults[i - 1]) + 1 : 0, 0, id)
  })
  // Each tab's blocks stay together, since they can't change places with the other's.
  const late = (id: string) => blocks.some((b) => b.id === id && b.tab)
  order.sort((a, b) => Number(late(a)) - Number(late(b)))
  const hiddenSeen = new Set<string>()
  const hidden: string[] = []
  if (Array.isArray(raw.hidden)) {
    for (const id of raw.hidden) {
      if (typeof id === 'string' && known.has(id) && !hiddenSeen.has(id)) {
        hiddenSeen.add(id)
        hidden.push(id)
      }
    }
  }
  return { order, hidden: [...hidden, ...added.filter((id) => !hiddenSeen.has(id))] }
}

function validateSidebars<K extends SidebarKind>(all: Record<K, readonly InspectorBlockDef[]>, raw?: unknown): Record<K, SidebarConfig> {
  const stored = isRecord(raw) ? raw : {}
  return Object.fromEntries((Object.keys(all) as K[]).map((kind) => [kind, validateSidebar(all[kind], stored[kind])])) as Record<K, SidebarConfig>
}

/**
 * Every block showed by default before version 4, and settings were stored whole, so a sidebar with
 * nothing hidden or moved was almost always that default and takes the new one. A block split
 * from one that was hidden is hidden too.
 */
function upgradeSidebars(sidebars: SidebarsSettings, raw: unknown, version: number): SidebarsSettings {
  const out = { ...sidebars }
  if (!isRecord(raw)) return out
  // Version 5 had the tabs without the switch for them.
  if (version === 5) return { ...validateSidebars(INSPECTOR_BLOCKS), pdf: out.pdf, md: out.md }
  const { xlsx } = out
  if (version < 4) {
    for (const kind of SIDEBAR_KINDS) {
      const { order } = out[kind]
      const was = raw[kind]
      if (!isRecord(was) || !Array.isArray(was.hidden)) continue
      const chosen = [...was.hidden]
      if (chosen.includes('paragraph')) chosen.push('spacing')
      if (chosen.includes('sheet')) chosen.push('encoding')
      if (!chosen.length && INSPECTOR_BLOCKS[kind].every((b, i) => b.id === order[i])) out[kind] = defaultSidebar(INSPECTOR_BLOCKS[kind])
      // One that's new since shows, as what's in it did.
      else out[kind] = { order, hidden: order.filter((id) => chosen.includes(id)) }
    }
  } else {
    // 1.2.0 hid the encoding on a new install by mistake.
    const meant = { order: xlsx.order, hidden: xlsx.hidden.filter((id) => id !== 'encoding') }
    if (isDefaultSidebar(INSPECTOR_BLOCKS.xlsx, meant)) out.xlsx = meant
  }
  return out
}

/**
 * The sidebars with tabs, the first time they're on. What someone chose is where theirs differ from the default. Those
 * choices are kept, and everything else is the default with tabs.
 */
function addTabs(sidebars: SidebarsSettings): TabbedSidebarsSettings {
  const from = (kind: TabbedSidebarKind): SidebarConfig => {
    const { order, hidden } = sidebars[kind]
    const before = defaultSidebar(INSPECTOR_BLOCKS[kind])
    const defaults = defaultSidebar(TABBED_BLOCKS[kind])
    const hid = (id: string) => hidden.includes(id) && !before.hidden.includes(id)
    const showed = (id: string) => before.hidden.includes(id) && !hidden.includes(id)
    return {
      order: order.join() === before.order.join() ? defaults.order : validateSidebar(TABBED_BLOCKS[kind], { order }).order,
      // Word's alt text for pictures was part of the image's block.
      hidden: defaults.order.filter((id) => hid(id) || (id === 'alt-text' && hid('image')) || (defaults.hidden.includes(id) && !showed(id))),
    }
  }
  return { docx: from('docx'), pptx: from('pptx'), xlsx: from('xlsx') }
}

export interface Settings {
  appIcon: AppIcon
  autosave: AutosaveSettings
  /** Seconds after typing stops before a slow preview (a LaTeX compile) rebuilds. */
  previewDelay: number
  /** Keep a copy of each saved version (see src-tauri/src/history.rs). */
  history: boolean
  /** Days a file or folder stays in Home's Recent list after it was last opened. */
  recentDays: number
  /** Per document kind: inspector block order and hidden block ids. */
  sidebars: SidebarsSettings
  /** The same for the inspectors with tabs. Null until those were first turned on, as they start from `sidebars`. */
  tabbedSidebars: TabbedSidebarsSettings | null
  labs: LabsSettings
}

export const DEFAULT_SETTINGS: Settings = {
  appIcon: 'dark',
  autosave: {
    enabled: true,
    delay: 3,
    kinds: {},
  },
  previewDelay: 3,
  history: true,
  recentDays: 30,
  sidebars: validateSidebars(INSPECTOR_BLOCKS),
  tabbedSidebars: null,
  labs: { pdfTables: false, tabbedSidebars: false, smartSidebar: false },
}

const KEY = 'workspace.settings'
/**
 * Stored with the settings. Before 2, PDFs started with autosave off, so a stored `pdf: false`
 * was almost always that default rather than a choice; version 1 settings drop it. Before 3, recent
 * files were kept for 3 days by default, so version 2 settings drop a stored 3 the same way.
 * Before 4, sidebars showed every block, and in 5 they had tabs (upgradeSidebars).
 */
const VERSION = 6

/** The delays Settings offers. Anything else in storage is ignored. */
const DELAYS = [1, 3, 10, 30]
export const PREVIEW_DELAYS = [1, 2, 3, 5, 10]
export const RECENT_DAYS = [1, 3, 7, 30]

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function load(): Settings {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(KEY) || '{}')
    if (!isRecord(parsed)) return DEFAULT_SETTINGS
    const appIcon = parsed.appIcon === 'blue' || parsed.appIcon === 'light' ? parsed.appIcon : DEFAULT_SETTINGS.appIcon
    const previewDelay = typeof parsed.previewDelay === 'number' && PREVIEW_DELAYS.includes(parsed.previewDelay) ? parsed.previewDelay : DEFAULT_SETTINGS.previewDelay
    const history = typeof parsed.history === 'boolean' ? parsed.history : DEFAULT_SETTINGS.history
    const version = typeof parsed.version === 'number' ? parsed.version : 1
    const oldDefault = version < 3 && parsed.recentDays === 3
    const recentDays = typeof parsed.recentDays === 'number' && RECENT_DAYS.includes(parsed.recentDays) && !oldDefault ? parsed.recentDays : DEFAULT_SETTINGS.recentDays
    const stored = validateSidebars(INSPECTOR_BLOCKS, parsed.sidebars)
    const sidebars = version < VERSION ? upgradeSidebars(stored, parsed.sidebars, version) : stored
    const on = (lab: keyof LabsSettings) => isRecord(parsed.labs) && parsed.labs[lab] === true
    const labs = { pdfTables: on('pdfTables'), tabbedSidebars: on('tabbedSidebars'), smartSidebar: on('smartSidebar') }
    const tabbed = version === 5 ? parsed.sidebars : parsed.tabbedSidebars
    const tabbedSidebars = isRecord(tabbed) ? validateSidebars(TABBED_BLOCKS, tabbed) : labs.tabbedSidebars ? addTabs(sidebars) : null
    if (!isRecord(parsed.autosave)) return { ...DEFAULT_SETTINGS, appIcon, previewDelay, history, recentDays, sidebars, tabbedSidebars, labs }
    const old = parsed.autosave
    const defaults = DEFAULT_SETTINGS.autosave
    const kinds = { ...defaults.kinds }
    if (isRecord(old.kinds)) {
      for (const kind of Object.keys(old.kinds)) {
        if (typeof old.kinds[kind] === 'boolean') kinds[kind] = old.kinds[kind]
      }
    }
    if (version < 2 && kinds.pdf === false) delete kinds.pdf
    const delay = typeof old.delay === 'number' && DELAYS.includes(old.delay) ? old.delay : defaults.delay
    // A build from before `enabled` stored the choice as whether a folder was picked.
    let enabled = defaults.enabled
    if (typeof old.enabled === 'boolean') enabled = old.enabled
    else if ('root' in old) enabled = typeof old.root === 'string' && old.root.length > 0
    return { autosave: { enabled, delay, kinds }, appIcon, previewDelay, history, recentDays, sidebars, tabbedSidebars, labs }
  } catch {
    return DEFAULT_SETTINGS
  }
}

export type SettingsPage = 'general' | 'appearance' | 'shortcuts' | 'autosave' | 'history' | 'sidebars' | 'ocr' | 'ai' | 'computers' | 'labs' | 'updates' | 'about' | 'licenses'

interface SettingsState extends Settings {
  /** Whether the Settings window is showing. */
  open: boolean
  /** The page it shows. */
  page: SettingsPage
  setOpen(open: boolean, page?: SettingsPage): void
  setPage(page: SettingsPage): void
  setAutosave(patch: Partial<AutosaveSettings>): void
  setPreviewDelay(seconds: number): void
  setHistory(on: boolean): void
  setRecentDays(days: number): void
  setAppIcon(icon: AppIcon): void
  setSidebar(kind: SidebarKind, config: SidebarConfig): void
  showBlock(kind: SidebarKind, id: string, shown: boolean): void
  resetSidebar(kind: SidebarKind): void
  resetSidebars(): void
  setLabs(patch: Partial<LabsSettings>): void
}

const persist = () => {
  const { autosave, appIcon, previewDelay, history, recentDays, sidebars, tabbedSidebars, labs } = useSettings.getState()
  localStorage.setItem(KEY, JSON.stringify({ version: VERSION, autosave, appIcon, previewDelay, history, recentDays, sidebars, tabbedSidebars, labs } satisfies Settings & { version: number }))
}

export const useSettings = create<SettingsState>((set, get) => ({
  ...load(),
  open: false,
  page: 'general',
  // Settings always opens on General, wherever it was left.
  setOpen: (open, page) => set(open ? { open, page: page ?? 'general' } : { open }),
  setPage: (page) => set({ page }),
  setAutosave: (patch) => {
    set({ autosave: { ...get().autosave, ...patch } })
    persist()
  },
  setPreviewDelay: (previewDelay) => {
    set({ previewDelay })
    persist()
  },
  setHistory: (history) => {
    set({ history })
    persist()
  },
  setRecentDays: (recentDays) => {
    set({ recentDays })
    persist()
  },
  setAppIcon: (appIcon) => {
    set({ appIcon })
    persist()
  },
  setSidebar: (kind, config) => {
    const { labs, sidebars, tabbedSidebars } = get()
    const valid = validateSidebar(inspectorBlocks(kind, labs.tabbedSidebars), config)
    if (tabbedSidebars && hasTabs(kind, labs.tabbedSidebars)) set({ tabbedSidebars: { ...tabbedSidebars, [kind]: valid } })
    else set({ sidebars: { ...sidebars, [kind]: valid } })
    persist()
  },
  showBlock: (kind, id, shown) => {
    const { order, hidden } = sidebarOf(get(), kind)
    const others = hidden.filter((h) => h !== id)
    get().setSidebar(kind, { order, hidden: shown ? others : [...others, id] })
  },
  resetSidebar: (kind) => get().setSidebar(kind, defaultSidebar(inspectorBlocks(kind, get().labs.tabbedSidebars))),
  resetSidebars: () => SIDEBAR_KINDS.forEach(get().resetSidebar),
  setLabs: (patch) => {
    const { sidebars, tabbedSidebars } = get()
    const labs = { ...get().labs, ...patch }
    set({ labs, tabbedSidebars: tabbedSidebars ?? (labs.tabbedSidebars ? addTabs(sidebars) : null) })
    persist()
  },
}))

/** Whether the Office inspectors have the smaller blocks, which both Labs' sidebars are made of. */
export const useTabbedSidebars = () => useSettings((s) => s.labs.tabbedSidebars || s.labs.smartSidebar)
