import type { ReactNode } from 'react'
import { create } from 'zustand'
import type { ConvertFormat } from '../lib/convertMeta'
import type { DocKind } from '../lib/kinds'
import * as platform from '../lib/platform'
import { isRemotePath, isServerPath } from '../lib/remote'
import type { ThemeDef } from '../lib/themes'
import { useSettings } from './settings'
import { collabHooks, getEditor, useWorkspace, type DocTab } from './workspace'
import { track } from './analytics'
import { kindOf } from '../lib/analytics/events'

// ── Command palette

export interface Picker {
  placeholder: string
  items(): PaletteItem[]
}

export interface PaletteItem {
  id: string
  label: string
  detail?: string
  group: 'Tabs' | 'Recent' | 'Folder' | 'Open' | 'Commands'
  path?: string
  icon?: ReactNode
  kind?: DocKind
  keys?: string
  keywords?: string
  disabled?: boolean
  /** The heading it's listed under when nothing is typed (“View”, “Settings”); `group` otherwise. */
  section?: string
  /** A setting's current value, shown at the row's end (“System”, “100%”). */
  value?: string
  /** For a setting that's on or off: a switch at the row's end. */
  on?: boolean
  run(): void | Promise<void>
}

export const usePalette = create<{
  open: boolean
  query: string
  picker: Picker | null
  setOpen(open: boolean, query?: string): void
  pick(picker: Picker): void
}>((set) => ({
  open: false,
  query: '',
  picker: null,
  setOpen: (open, query = '') => {
    if (open) track('feature_used', { feature: 'command_palette' })
    set({ open, query, picker: null })
  },
  pick: (picker) => set({ open: true, query: '', picker }),
}))

const sources: (() => PaletteItem[])[] = []
export const sourceItems = () => sources.flatMap((s) => s())
export function addPaletteSource(source: () => PaletteItem[]) {
  sources.push(source)
  return () => {
    const i = sources.indexOf(source)
    if (i !== -1) sources.splice(i, 1)
  }
}

// ── Convert dialog

export type ConvertModalMode = 'convert' | 'bundle'

interface ConvertModalState {
  open: boolean
  mode: ConvertModalMode
  tabId: string | null
  format: ConvertFormat | null
  openConvert(tabId?: string | null, format?: ConvertFormat): void
  openBundle(): void
  close(): void
}

export const useConvertDialog = create<ConvertModalState>((set) => ({
  open: false,
  mode: 'convert',
  tabId: null,
  format: null,
  openConvert: (tabId = null, format) => set({ open: true, mode: 'convert', tabId, format: format ?? null }),
  openBundle: () => set({ open: true, mode: 'bundle', tabId: null, format: null }),
  close: () => set({ open: false, tabId: null, format: null }),
}))

// ── Version history

export const useVersionHistory = create<{ tabId: string | null; show(tabId: string | null): void }>((set) => ({
  tabId: null,
  show: (tabId) => {
    if (tabId) track('feature_used', { feature: 'version_history', kind: kindOf(useWorkspace.getState().tabs.find((t) => t.id === tabId)?.kind) })
    set({ tabId })
  },
}))

/** Offers to save a document that has no file yet, for what needs one: its versions. `then` runs once it's saved. */
export function saveFirst(tabId: string, then: () => void) {
  void platform.confirmDialog('Writan keeps a version each time you save.', { title: 'Save this document to start its history', okLabel: 'Save…', kind: 'info' }).then(async (ok) => {
    if (ok && (await useWorkspace.getState().save(tabId)) && useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path) then()
  })
}

export function showVersionHistory(tabId = useWorkspace.getState().activeId) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  if (!tab) return
  if (!tab.path) {
    return saveFirst(tabId, () => showVersionHistory(tabId))
  }
  if (isRemotePath(tab.path) && !isServerPath(tab.path)) {
    void platform.showError('Writan keeps versions only of files on this computer and on servers.', 'No versions here')
    return
  }
  if (!useSettings.getState().history) {
    void platform
      .confirmDialog('Version history is off, so Writan isn’t keeping copies when you save. Turn it on?', { okLabel: 'Turn on', kind: 'info' })
      .then((ok) => {
        if (!ok) return
        useSettings.getState().setHistory(true)
        useVersionHistory.getState().show(tabId)
      })
    return
  }
  useVersionHistory.getState().show(tabId)
}

export function formatVersionSize(n: number) {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${Math.round(n / 1024)} KB`
  return `${(n / (1024 * 1024)).toFixed(1)} MB`
}

// ── New file picker

export const useNewFile = create<{ open: boolean; setOpen(open: boolean): void }>((set) => ({
  open: false,
  setOpen: (open) => set({ open }),
}))

// ── Theme editor

export interface ThemeEditorSession {
  theme: ThemeDef
  editing: boolean
  key: number
}

export const useThemeEditor = create<{ session: ThemeEditorSession | null; open(theme: ThemeDef, editing: boolean): void; close(): void }>((set) => ({
  session: null,
  open: (theme, editing) => {
    track('feature_used', { feature: 'theme_editor' })
    set({ session: { theme: structuredClone(theme), editing, key: Date.now() } })
  },
  close: () => set({ session: null }),
}))

// ── Share panel & join dialog

export const useSharePanel = create<{ tabId: string | null; joining: boolean }>(() => ({ tabId: null, joining: false }))
export const showSharePanel = (tabId = useWorkspace.getState().activeId) => useSharePanel.setState({ tabId })
export const showJoinDialog = () => useSharePanel.setState({ joining: true, tabId: null })

// ── Renaming

/** What's being renamed: a document's file, or a tab without one. */
export const useRenaming = create<{ on: { path: string } | { tabId: string } | null }>(() => ({ on: null }))

// ── A file's password

export const usePasswordDialog = create<{ tabId: string | null }>(() => ({ tabId: null }))

/** Office documents that are open: not one still asking for its password, or one someone else shares. */
export const canSetPassword = (tab: DocTab) => ['docx', 'pptx', 'xlsx'].includes(tab.kind) && !!getEditor(tab.id) && collabHooks.keeper(tab.id) === null
