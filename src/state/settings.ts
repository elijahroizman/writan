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
  /** Plain-word condition for blocks that only appear when a matching selection or feature is active. */
  when?: string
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
}

export type SidebarsSettings = Record<SidebarKind, SidebarConfig>

export const SIDEBAR_KINDS: readonly SidebarKind[] = ['docx', 'pptx', 'xlsx', 'pdf', 'md']

export const INSPECTOR_BLOCKS: Record<SidebarKind, readonly InspectorBlockDef[]> = {
  docx: [
    { id: 'text', label: 'Text' },
    { id: 'paragraph', label: 'Paragraph' },
    { id: 'insert', label: 'Insert' },
    { id: 'references', label: 'References' },
    { id: 'header-footer', label: 'Header & footer', when: 'In a header or footer' },
    { id: 'equation', label: 'Equation', when: 'With an equation selected' },
    { id: 'image', label: 'Image and shape', when: 'With an image or shape selected' },
    { id: 'table', label: 'Table', when: 'In a table' },
    { id: 'comments', label: 'Comments' },
    { id: 'linked-excel', label: 'Linked Excel' },
    { id: 'page', label: 'Page' },
    { id: 'check', label: 'Check' },
    { id: 'file', label: 'File' },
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
    { id: 'footers', label: 'Footers', when: 'With nothing selected' },
    { id: 'design', label: 'Design' },
    { id: 'size', label: 'Slide size', when: 'With nothing selected' },
    { id: 'linked-excel', label: 'Linked Excel' },
    { id: 'present', label: 'Present' },
    { id: 'check', label: 'Check' },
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
    { id: 'conditional', label: 'Conditional formatting' },
    { id: 'validation', label: 'Data validation' },
    { id: 'rows-columns', label: 'Rows and columns' },
    { id: 'page-setup', label: 'Page setup' },
    { id: 'sheet', label: 'Sheet' },
    { id: 'check', label: 'Check' },
    { id: 'file', label: 'File' },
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

export function defaultSidebar(kind: SidebarKind): SidebarConfig {
  return { order: INSPECTOR_BLOCKS[kind].map((b) => b.id), hidden: [] }
}

export function defaultSidebars(): SidebarsSettings {
  return {
    docx: defaultSidebar('docx'),
    pptx: defaultSidebar('pptx'),
    xlsx: defaultSidebar('xlsx'),
    pdf: defaultSidebar('pdf'),
    md: defaultSidebar('md'),
  }
}

export function validateSidebar(kind: SidebarKind, raw: unknown): SidebarConfig {
  const defaults = INSPECTOR_BLOCKS[kind].map((b) => b.id)
  if (!isRecord(raw)) return { order: defaults, hidden: [] }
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
  // One that's new since goes after the one it's after by default.
  defaults.forEach((id, i) => {
    if (!seen.has(id)) order.splice(i ? order.indexOf(defaults[i - 1]) + 1 : 0, 0, id)
  })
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
  return { order, hidden }
}

export function validateSidebars(raw: unknown): SidebarsSettings {
  const out = defaultSidebars()
  if (!isRecord(raw)) return out
  for (const kind of SIDEBAR_KINDS) {
    if (kind in raw) out[kind] = validateSidebar(kind, raw[kind])
  }
  return out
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
  sidebars: defaultSidebars(),
  labs: { pdfTables: false },
}

const KEY = 'workspace.settings'
/**
 * Stored with the settings. Before 2, PDFs started with autosave off, so a stored `pdf: false`
 * was almost always that default rather than a choice; version 1 settings drop it. Before 3, recent
 * files were kept for 3 days by default, so version 2 settings drop a stored 3 the same way.
 */
const VERSION = 3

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
    const sidebars = validateSidebars(parsed.sidebars)
    const labs = { pdfTables: isRecord(parsed.labs) && parsed.labs.pdfTables === true }
    if (!isRecord(parsed.autosave)) return { ...DEFAULT_SETTINGS, appIcon, previewDelay, history, recentDays, sidebars, labs }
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
    return { autosave: { enabled, delay, kinds }, appIcon, previewDelay, history, recentDays, sidebars, labs }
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
  resetSidebar(kind: SidebarKind): void
  resetSidebars(): void
  setLabs(patch: Partial<LabsSettings>): void
}

const persist = () => {
  const { autosave, appIcon, previewDelay, history, recentDays, sidebars, labs } = useSettings.getState()
  localStorage.setItem(KEY, JSON.stringify({ version: VERSION, autosave, appIcon, previewDelay, history, recentDays, sidebars, labs } satisfies Settings & { version: number }))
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
    set({ sidebars: { ...get().sidebars, [kind]: validateSidebar(kind, config) } })
    persist()
  },
  resetSidebar: (kind) => {
    set({ sidebars: { ...get().sidebars, [kind]: defaultSidebar(kind) } })
    persist()
  },
  resetSidebars: () => {
    set({ sidebars: defaultSidebars() })
    persist()
  },
  setLabs: (patch) => {
    set({ labs: { ...get().labs, ...patch } })
    persist()
  },
}))
