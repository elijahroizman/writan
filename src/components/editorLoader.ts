// Loads each document type's editor module (and, for Office formats, kicks off its WebAssembly
// module and base fonts at the exact same instant). Kept separate from EditorSlot.tsx so
// workspace actions and UI intent handlers (hover/pointerdown) can warm an editor without pulling
// in EditorSlot or creating circular imports with state/workspace.ts.

import type { ComponentType } from 'react'
import { engineKindOf, loadEngine } from '../engine/load'
import type { DocTab } from '../state/workspace'

export interface EditorProps {
  tab: DocTab
  active: boolean
  /** On screen in split view's other pane: not focused, but not to be put to sleep either. */
  visible?: boolean
}

type EditorModule = { default: ComponentType<EditorProps> }

const EDITOR_LOADERS: Record<string, () => Promise<EditorModule>> = {
  md: () => import('../editors/markdown/MarkdownEditor'),
  txt: () => import('../editors/text/TextEditor'),
  pdf: () => import('../editors/pdf/PdfEditor'),
  docx: () => import('../editors/docx/DocxEditor'),
  pptx: () => import('../editors/pptx/PptxEditor'),
  xlsx: () => import('../editors/xlsx/SheetEditor'),
  csv: () => import('../editors/xlsx/SheetEditor'),
  image: () => import('../editors/image/ImageEditor'),
}

const loadPluginEditorModule = () => import('../plugins/PluginEditor')

export const OFFICE_KINDS: ReadonlySet<string> = new Set(['docx', 'pptx', 'xlsx', 'csv'])
export const loadedEditors: Record<string, ComponentType<EditorProps>> = {}
let loadedPluginEditor: ComponentType<EditorProps> | null = null
const pendingEditors: Record<string, Promise<EditorModule>> = {}
let pendingPluginEditor: Promise<EditorModule> | null = null

/** Normalizes kinds that share an editor module so warming one warms both (xlsx/csv). */
function editorKey(kind: string): string | null {
  if (!Object.hasOwn(EDITOR_LOADERS, kind)) return null
  return kind === 'csv' ? 'xlsx' : kind
}

/** Returns the already-loaded editor component for `kind`, or null if its chunk hasn't resolved yet. */
export function cachedEditor(kind: string): ComponentType<EditorProps> | null {
  const key = editorKey(kind)
  if (!key) return loadedPluginEditor
  return loadedEditors[key] ?? loadedEditors[kind] ?? null
}

/**
 * Loads the editor module for `kind` (or PluginEditor for optional plugins such as LaTeX). For
 * Office kinds, starts fetching the format's WASM module and base fonts in parallel unless
 * `warmEngine: false` is passed (used by idle preloading before its active-tab guard).
 */
export function loadEditor(kind: string, { warmEngine = true }: { warmEngine?: boolean } = {}): Promise<EditorModule> {
  const engineKind = warmEngine ? engineKindOf(kind) : null
  if (engineKind) {
    // Start the .wasm fetch + glue import synchronously (0 waterfall hops) and load base fonts
    // in parallel so fonts.css never delays the WASM download.
    void loadEngine(engineKind).catch(() => {})
    void import('../engine/preload')
      .then((m) => m.preloadBaseFonts())
      .catch(() => {})
  }

  const key = editorKey(kind)
  if (!key) {
    if (loadedPluginEditor) return Promise.resolve({ default: loadedPluginEditor })
    return (pendingPluginEditor ??= loadPluginEditorModule()
      .then((m) => {
        loadedPluginEditor = m.default
        return m
      })
      .catch((err) => {
        pendingPluginEditor = null
        throw err
      }))
  }

  const existing = loadedEditors[key]
  if (existing) return Promise.resolve({ default: existing })
  return (pendingEditors[key] ??= EDITOR_LOADERS[key]()
    .then((m) => {
      loadedEditors[key] = m.default
      if (key === 'xlsx') loadedEditors.csv = m.default
      return m
    })
    .catch((err) => {
      delete pendingEditors[key]
      throw err
    }))
}

let intentTimer: ReturnType<typeof setTimeout> | undefined

/** Cancels any pending hover/focus warm-up so passing over unrelated items never fetches their WASM. */
export function cancelWarm() {
  if (intentTimer !== undefined) {
    clearTimeout(intentTimer)
    intentTimer = undefined
  }
}

/** Fire-and-forget editor + engine warm-up on user intent (pointerdown, create/open). */
export function warmEditor(kind: string) {
  cancelWarm()
  void loadEditor(kind).catch(() => {})
}

/** Schedules `warmEditor(kind)` after a brief hover/focus dwell, replacing any prior pending warm-up. */
export function scheduleWarm(kind: string, delayMs = 75) {
  cancelWarm()
  intentTimer = setTimeout(() => {
    intentTimer = undefined
    void loadEditor(kind).catch(() => {})
  }, delayMs)
}
