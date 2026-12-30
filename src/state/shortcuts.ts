import { create } from 'zustand'
import type { HotkeyChord, ParsedHotkeyChord } from '@tanstack/react-hotkeys'
import { areHotkeysEqual, formatForDisplay, matchesKeyboardEvent, normalizeHotkey, parseHotkey, validateHotkey } from '@tanstack/react-hotkeys'
import { KEY_PLATFORM, keyLabel } from '../lib/keys'
import { isMac, isTauri, revealLabel } from '../lib/platform'

/**
 * Every keyboard shortcut Writan knows about, and the user's changes to them.
 *
 * Keys are TanStack Hotkeys strings, such as "Mod+Shift+N", where Mod is ⌘ on a Mac and Ctrl
 * elsewhere. Each is normalized for this platform, so equal keys are equal strings. Hotkeys reads
 * key presses (lib/keys.ts and the matching below) and shows the keys (`keyLabel`).
 */

/** Where a shortcut works: everywhere, in one kind of editor, in both documents and presentations, or in those and workbooks. */
export type Scope = 'app' | 'docx' | 'pptx' | 'xlsx' | 'pdf' | 'text' | 'office'

export interface ShortcutDef {
  id: string
  label: string
  group: string
  scope: Scope
  /** Default keys; '' for none. */
  keys: string
  /** Go to tab 1–9: the keys run from `keys` (Mod+1) through this digit. */
  through?: number
  /** More keys for the same shortcut while it has its default keys: the numpad's + zooms in, F5 plays the slideshow. */
  alternates?: string[]
  /** The editor engine already answers the default keys; Writan steps in only once they change. */
  builtIn?: boolean
  /** A built-in shortcut whose engine keys aren't its default: Writan answers `keys`, and the engine must not see these. */
  engineKeys?: string
  /** Works on objects and slides: its keys do nothing while text on the slide is being typed, or during the slideshow. */
  objectKeys?: boolean
  /** Starts the slideshow, which its keys do while text is being typed too (`playsWhileTyping`). */
  startsShow?: boolean
  /** Shown for reference but can't be changed (the system or the engine owns it). */
  fixed?: boolean
  platform?: 'mac' | 'windows'
}

/** Keys in their one form for this platform: "Mod+Control+T" is "Control+Meta+T" on a Mac. */
const normal = (keys: string) => (keys ? normalizeHotkey(keys, KEY_PLATFORM) : '')

const DEFAULTS: ShortcutDef[] = [
  // ── Files and tabs (the menu bar's items)
  { id: 'new-tab', label: 'New tab', group: 'Files and tabs', scope: 'app', keys: 'Mod+T' },
  { id: 'new', label: 'New file…', group: 'Files and tabs', scope: 'app', keys: 'Mod+N' },
  // ⌘O's dialog opens a folder too.
  { id: 'open', label: 'Open…', group: 'Files and tabs', scope: 'app', keys: 'Mod+O' },
  { id: 'open-folder', label: 'Open folder…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'open-from-computer', label: 'Open from another computer…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'close-folder', label: 'Close folder', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'save', label: 'Save', group: 'Files and tabs', scope: 'app', keys: 'Mod+S' },
  { id: 'save-as', label: 'Save as…', group: 'Files and tabs', scope: 'app', keys: 'Mod+Shift+S' },
  // A browser keeps ⌘R for reloading the page: its files aren't on a disk to reload from.
  { id: 'revert', label: 'Reload from disk', group: 'Files and tabs', scope: 'app', keys: isTauri ? 'Mod+R' : '' },
  { id: 'convert-file', label: 'Convert file…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'edit-as-word', label: 'Edit PDF as Word document', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'ocr-document', label: 'Recognize text (OCR)…', group: 'Files and tabs', scope: 'app', keys: 'Mod+Alt+O' },
  { id: 'copy-markdown', label: 'Copy as Markdown (for LLMs)', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'export-pdf', label: 'Export as PDF', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'bundle-pdf', label: 'Bundle open files into one PDF…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'print', label: 'Print…', group: 'Files and tabs', scope: 'app', keys: 'Mod+P' },
  { id: 'close-tab', label: 'Close tab', group: 'Files and tabs', scope: 'app', keys: 'Mod+W' },
  { id: 'reopen-tab', label: 'Reopen closed tab', group: 'Files and tabs', scope: 'app', keys: 'Mod+Shift+T' },
  { id: 'version-history', label: 'Version history…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'reveal', label: revealLabel, group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'password', label: 'Password…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'report-render', label: 'This document looks wrong…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'share', label: 'Share…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'join-shared', label: 'Join a shared document…', group: 'Files and tabs', scope: 'app', keys: '' },
  { id: 'duplicate-tab', label: 'Duplicate tab', group: 'Files and tabs', scope: 'app', keys: 'Mod+Shift+D' },
  { id: 'next-tab', label: 'Next tab', group: 'Files and tabs', scope: 'app', keys: isMac ? 'Mod+Shift+[BracketRight]' : 'Mod+Tab' },
  { id: 'prev-tab', label: 'Previous tab', group: 'Files and tabs', scope: 'app', keys: isMac ? 'Mod+Shift+[BracketLeft]' : 'Mod+Shift+Tab' },
  { id: 'tab-number', label: 'Go to tab 1–9', group: 'Files and tabs', scope: 'app', keys: 'Mod+1', through: 9, fixed: true },
  { id: 'settings', label: 'Settings', group: 'Files and tabs', scope: 'app', keys: 'Mod+,' },
  { id: 'install-cli', label: 'Install the writan command in PATH', group: 'Files and tabs', scope: 'app', keys: '', platform: 'mac' },
  { id: 'quit', label: 'Quit Writan', group: 'Files and tabs', scope: 'app', keys: 'Mod+Q', platform: 'mac' },

  // ── View
  { id: 'command-palette', label: 'Command palette', group: 'View', scope: 'app', keys: 'Mod+K' },
  { id: 'find', label: 'Find', group: 'View', scope: 'app', keys: 'Mod+F' },
  // Word's keys; ⌘H on a Mac hides the app.
  { id: 'replace', label: 'Find and replace', group: 'View', scope: 'app', keys: isMac ? 'Control+H' : 'Mod+H' },
  { id: 'toggle-explorer', label: 'Show or hide the folder', group: 'View', scope: 'app', keys: 'Mod+Shift+E' },
  { id: 'split-view', label: 'Split view', group: 'View', scope: 'app', keys: 'Mod+Shift+[Backslash]' },
  { id: 'toggle-left', label: 'Show or hide sidebar', group: 'View', scope: 'app', keys: 'Mod+\\' },
  { id: 'toggle-right', label: 'Show or hide inspector', group: 'View', scope: 'app', keys: 'Mod+Alt+\\' },
  { id: 'zoom-in', label: 'Zoom in', group: 'View', scope: 'app', keys: 'Mod+=', alternates: ['Mod++'] },
  { id: 'zoom-out', label: 'Zoom out', group: 'View', scope: 'app', keys: 'Mod+-' },
  { id: 'zoom-reset', label: 'Reset zoom', group: 'View', scope: 'app', keys: 'Mod+0' },
  { id: 'focus-mode', label: 'Focus mode', group: 'View', scope: 'app', keys: 'Mod+.' },
  { id: 'typewriter', label: 'Typewriter scrolling', group: 'View', scope: 'app', keys: 'Mod+Alt+T' },
  { id: 'focus-dim', label: 'Dim other paragraphs in focus mode', group: 'View', scope: 'app', keys: '' },
  { id: 'toggle-theme', label: 'Switch between light and dark', group: 'View', scope: 'app', keys: 'Mod+Shift+L' },
  // ⌥⌘A is Add comment on a Mac.
  { id: 'change-theme', label: 'Change theme…', group: 'View', scope: 'app', keys: isMac ? 'Mod+Control+T' : 'Mod+Alt+A' },
  { id: 'toggle-fullscreen', label: 'Full screen', group: 'View', scope: 'app', keys: 'F11', platform: 'windows' },
  { id: 'fullscreen-mac', label: 'Full screen', group: 'View', scope: 'app', keys: 'Mod+Control+F', fixed: true, platform: 'mac' },
  { id: 'view-read', label: 'Read', group: 'View', scope: 'app', keys: 'Mod+Alt+1' },
  { id: 'view-split', label: 'Edit with preview', group: 'View', scope: 'app', keys: 'Mod+Alt+2' },
  { id: 'view-write', label: 'Edit source', group: 'View', scope: 'app', keys: 'Mod+Alt+3' },
  { id: 'view-cycle', label: 'Next view', group: 'View', scope: 'app', keys: 'Mod+E' },

  // ── Editing (everywhere)
  { id: 'undo', label: 'Undo', group: 'Editing', scope: 'app', keys: 'Mod+Z', fixed: true },
  { id: 'redo', label: 'Redo', group: 'Editing', scope: 'app', keys: 'Mod+Shift+Z', fixed: true },
  { id: 'cut', label: 'Cut', group: 'Editing', scope: 'app', keys: 'Mod+X', fixed: true },
  { id: 'copy', label: 'Copy', group: 'Editing', scope: 'app', keys: 'Mod+C', fixed: true },
  { id: 'paste', label: 'Paste', group: 'Editing', scope: 'app', keys: 'Mod+V', fixed: true },
  { id: 'select-all', label: 'Select all', group: 'Editing', scope: 'app', keys: 'Mod+A', fixed: true },
  { id: 'ask-agent', label: 'Ask an agent at the selection…', group: 'Editing', scope: 'app', keys: 'Mod+J' },

  // ── Text, in documents and presentations
  { id: 'text.bold', label: 'Bold', group: 'Text (documents and presentations)', scope: 'text', keys: 'Mod+B', builtIn: true },
  { id: 'text.italic', label: 'Italic', group: 'Text (documents and presentations)', scope: 'text', keys: 'Mod+I', builtIn: true },
  { id: 'text.underline', label: 'Underline', group: 'Text (documents and presentations)', scope: 'text', keys: 'Mod+U', builtIn: true },

  // ── Formatting, in documents, presentations and workbooks
  // Word's own keys since it gave ⇧⌘V to pasting only the text, which it does here too.
  { id: 'format.copy', label: 'Copy formatting', group: 'Formatting (documents, workbooks and presentations)', scope: 'office', keys: 'Mod+Alt+C' },
  { id: 'format.paste', label: 'Paste formatting', group: 'Formatting (documents, workbooks and presentations)', scope: 'office', keys: 'Mod+Alt+V' },
  { id: 'format.painter', label: 'Format painter', group: 'Formatting (documents, workbooks and presentations)', scope: 'office', keys: '' },

  // ── Documents (.docx)
  // The engine's own key for a link is ⌘K, which opens the command palette instead.
  { id: 'docx.link', label: 'Link', group: 'Document', scope: 'docx', keys: 'Mod+Shift+K', builtIn: true, engineKeys: 'Mod+K' },
  // Word's own keys; ⌥⌘M on a Mac is the Window menu's Minimize All.
  { id: 'docx.comment', label: 'Add comment', group: 'Document', scope: 'docx', keys: isMac ? 'Mod+Alt+A' : 'Mod+Alt+M' },
  { id: 'docx.header', label: 'Edit header', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.footer', label: 'Edit footer', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.footnote', label: 'Insert footnote', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.endnote', label: 'Insert endnote', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.section-break', label: 'Insert section break', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.column-break', label: 'Insert column break', group: 'Document', scope: 'docx', keys: 'Mod+Shift+Enter', builtIn: true },
  { id: 'docx.watermark', label: 'Watermark', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.contents', label: 'Insert table of contents', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.caption', label: 'Caption', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.cross-reference', label: 'Cross-reference', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.bookmark', label: 'Bookmark', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.figures', label: 'Table of figures', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.citation', label: 'Citation', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.bibliography', label: 'Bibliography', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.update-fields', label: 'Update fields (table of contents, cross-references, captions, indexes, citations)', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.math', label: 'Insert LaTeX math', group: 'Document', scope: 'docx', keys: 'Alt+=' },
  // Word's ⇧⌘E is Show or hide the folder here.
  { id: 'docx.track-changes', label: 'Track changes', group: 'Document', scope: 'docx', keys: '' },
  { id: 'docx.markup', label: 'Show tracked changes markup', group: 'Document', scope: 'docx', keys: '' },

  // ── Workbooks (.xlsx)
  // Excel's own is Ctrl+Shift+F2, which needs Fn on many keyboards, so it's Word's here too.
  { id: 'xlsx.comment', label: 'Add comment', group: 'Workbook', scope: 'xlsx', keys: isMac ? 'Mod+Alt+A' : 'Mod+Alt+M' },
  { id: 'xlsx.link', label: 'Add or edit link', group: 'Workbook', scope: 'xlsx', keys: 'Mod+Shift+K' },
  { id: 'xlsx.sparklines', label: 'Insert sparklines…', group: 'Workbook', scope: 'xlsx', keys: '' },
  { id: 'xlsx.note', label: 'Add note', group: 'Workbook', scope: 'xlsx', keys: 'Shift+F2' },

  // ── Presentations (.pptx)
  // PowerPoint's keys. ⌘M on a Mac minimizes the window, as in every app.
  { id: 'pptx.new-slide', label: 'New slide', group: 'Presentation', scope: 'pptx', keys: isMac ? 'Mod+Shift+N' : 'Mod+M', objectKeys: true },
  { id: 'pptx.duplicate', label: 'Duplicate', group: 'Presentation', scope: 'pptx', keys: 'Mod+D', objectKeys: true },
  { id: 'pptx.group', label: 'Group', group: 'Presentation', scope: 'pptx', keys: 'Mod+G', objectKeys: true },
  { id: 'pptx.ungroup', label: 'Ungroup', group: 'Presentation', scope: 'pptx', keys: 'Mod+Shift+G', objectKeys: true },
  { id: 'pptx.front', label: 'Bring to front', group: 'Presentation', scope: 'pptx', keys: 'Mod+Shift+F' },
  { id: 'pptx.forward', label: 'Bring forward', group: 'Presentation', scope: 'pptx', keys: 'Mod+Alt+Shift+F' },
  { id: 'pptx.backward', label: 'Send backward', group: 'Presentation', scope: 'pptx', keys: 'Mod+Alt+Shift+B' },
  { id: 'pptx.back', label: 'Send to back', group: 'Presentation', scope: 'pptx', keys: 'Mod+Shift+B' },
  { id: 'pptx.comment', label: 'Add comment', group: 'Presentation', scope: 'pptx', keys: isMac ? 'Mod+Alt+A' : 'Mod+Alt+M' },
  { id: 'pptx.notes', label: 'Show or hide speaker notes', group: 'Presentation', scope: 'pptx', keys: '' },
  // F5 and Shift+F5 are PowerPoint's.
  { id: 'pptx.present', label: 'Play from this slide', group: 'Presentation', scope: 'pptx', keys: 'Mod+Enter', alternates: ['Shift+F5'], objectKeys: true, startsShow: true },
  { id: 'pptx.present-start', label: 'Play from start', group: 'Presentation', scope: 'pptx', keys: 'Mod+Shift+Enter', alternates: ['F5'], objectKeys: true, startsShow: true },
  // PowerPoint's key.
  { id: 'pptx.presenter', label: 'Presenter view', group: 'Presentation', scope: 'pptx', keys: 'Alt+F5', objectKeys: true, startsShow: true },
  { id: 'pptx.math', label: 'Insert LaTeX math', group: 'Presentation', scope: 'pptx', keys: 'Alt+=' },

  // ── PDFs
  { id: 'pdf.comment', label: 'Add comment', group: 'PDF', scope: 'pdf', keys: isMac ? 'Mod+Alt+A' : 'Mod+Alt+M' },
].filter((s) => !s.platform || (s.platform === 'mac') === isMac) as ShortcutDef[]

export const SHORTCUTS: ShortcutDef[] = DEFAULTS.map((s) => ({ ...s, keys: normal(s.keys), engineKeys: s.engineKeys && normal(s.engineKeys), alternates: s.alternates?.map(normal) }))

const BY_ID = new Map(SHORTCUTS.map((s) => [s.id, s]))

/** Whether two scopes can see the same key press. */
export function scopesOverlap(a: Scope, b: Scope) {
  return a === b || KINDS[a].some((kind) => KINDS[b].includes(kind))
}

/** The kinds of document a scope is for. */
const KINDS: Record<Scope, string[]> = {
  app: ['docx', 'pptx', 'xlsx', 'pdf'],
  office: ['docx', 'pptx', 'xlsx'],
  text: ['docx', 'pptx'],
  docx: ['docx'],
  pptx: ['pptx'],
  xlsx: ['xlsx'],
  pdf: ['pdf'],
}

/** The scope of the document in a tab of this kind, if it has shortcuts of its own. */
export const scopeOf = (kind: string | undefined): Scope | null => (kind === 'docx' || kind === 'pptx' || kind === 'xlsx' || kind === 'pdf' ? kind : null)

// ── Saved changes

const KEY = 'workspace.hotkeys'
/** Where Writan 1.1 and earlier saved changes, in Mac keys ("⇧⌘N"). Left in place for an older version. */
const OLD_KEY = 'workspace.shortcuts'

/** The keys a shortcut answers with these keys of its own: the range for tab 1–9, and alternates while on the default. */
function bindingsOf(def: ShortcutDef, keys: string): string[] {
  if (!keys) return []
  if (def.through) return Array.from({ length: def.through }, (_, i) => normal(`Mod+${i + 1}`))
  return keys === def.keys && def.alternates ? [keys, ...def.alternates] : [keys]
}

/** Whether a shortcut with keys `defKeys` answers `keys`, or the key press that recorded them. */
function answers(def: ShortcutDef, defKeys: string, keys: string, press?: KeyboardEvent): boolean {
  return bindingsOf(def, defKeys).some((k) => areHotkeysEqual(k as HotkeyChord, keys as HotkeyChord, KEY_PLATFORM) || (!!press && pressed(press, k)))
}

function clashesWithFixed(scope: Scope, keys: string): boolean {
  return SHORTCUTS.some((s) => s.fixed && scopesOverlap(s.scope, scope) && answers(s, s.keys, keys))
}

function read(key: string): unknown {
  try {
    const raw = localStorage.getItem(key)
    return raw === null ? undefined : JSON.parse(raw)
  } catch {
    return null
  }
}

function load(): Record<string, string> {
  const saved = read(KEY)
  if (saved === undefined) {
    // Changes saved in Mac keys move to Hotkeys strings once.
    const old = read(OLD_KEY)
    if (old === undefined || typeof old !== 'object' || old === null || Array.isArray(old)) return {}
    const custom = valid(Object.fromEntries(Object.entries(old).map(([id, keys]) => [id, typeof keys === 'string' ? fromMacKeys(keys) : null])))
    write(custom)
    return custom
  }
  return valid(saved)
}

function valid(saved: unknown): Record<string, string> {
  if (typeof saved !== 'object' || saved === null || Array.isArray(saved)) return {}
  const out: Record<string, string> = {}
  for (const [id, keys] of Object.entries(saved)) {
    const def = BY_ID.get(id)
    if (!def || def.fixed || typeof keys !== 'string') continue
    try {
      if (keys === '') out[id] = ''
      else if (isValidKeys(keys) && !clashesWithFixed(def.scope, normal(keys))) out[id] = normal(keys)
    } catch {
      /* keys Hotkeys can't read: the shortcut keeps its default */
    }
  }
  return out
}

function write(custom: Record<string, string>) {
  try {
    localStorage.setItem(KEY, JSON.stringify(custom))
  } catch {
    /* non-browser or restricted storage */
  }
}

// Writan 1.1's key names. It read punctuation by the key's place on a US keyboard, so ⇧ with
// punctuation becomes that place ("⇧⌘[" is Mod+Shift+[BracketLeft]); Hotkeys can't write Shift+[.
const MAC_KEY_NAMES: Record<string, string> = { '↩': 'Enter', '⌫': 'Backspace', '⌦': 'Delete', '⇥': 'Tab', Esc: 'Escape', '←': 'ArrowLeft', '→': 'ArrowRight', '↑': 'ArrowUp', '↓': 'ArrowDown' }
const MAC_KEY_PLACES: Record<string, string> = { ',': 'Comma', '.': 'Period', '/': 'Slash', ';': 'Semicolon', "'": 'Quote', '`': 'Backquote', '=': 'Equal', '-': 'Minus', '\\': 'Backslash', ']': 'BracketRight', '[': 'BracketLeft' }

/** Keys saved by Writan 1.1 ("⇧⌘N", ⌘ meaning Ctrl off a Mac) as a Hotkeys string, or null when they can't be read. */
export function fromMacKeys(keys: string): string | null {
  if (keys === '') return ''
  const m = /^(⌃?)(⌥?)(⇧?)(⌘?)([^⌃⌥⇧⌘]+)$/.exec(keys)
  if (!m) return null
  const [, control, alt, shift, command, key] = m
  const name = MAC_KEY_NAMES[key] ?? (shift && MAC_KEY_PLACES[key] ? `[${MAC_KEY_PLACES[key]}]` : key)
  const hotkey = [command && 'Mod', control && 'Control', alt && 'Alt', shift && 'Shift', name].filter(Boolean).join('+')
  return validateHotkey(hotkey).valid ? normal(hotkey) : null
}

interface ShortcutState {
  /** Changed shortcuts by id; '' means the user removed it. */
  custom: Record<string, string>
  /**
   * Set one shortcut's keys, taking them away from anything else they would clash with. Returns
   * what lost them. `press` is the key press that recorded them, which also finds keys written
   * another way that the same press runs.
   */
  assign(id: string, keys: string, press?: KeyboardEvent): ShortcutDef[]
  reset(id: string): void
  resetAll(): void
}

export const useShortcuts = create<ShortcutState>((_set, get) => ({
  custom: load(),
  assign: (id, keys, press) => {
    const def = BY_ID.get(id)
    if (!def || def.fixed) return []
    if (keys && !isValidKeys(keys)) return []
    keys = normal(keys)
    const losers = keys ? clashes(id, keys, get().custom, press) : []
    if (losers.some((other) => other.fixed)) return []
    const custom = { ...get().custom }
    for (const other of losers) custom[other.id] = ''
    custom[id] = keys
    for (const s of [def, ...losers]) if (custom[s.id] === s.keys) delete custom[s.id]
    save(custom)
    return losers
  },
  reset: (id) => {
    const def = BY_ID.get(id)
    if (!def || def.fixed) return
    const custom = { ...get().custom }
    delete custom[id]
    // Taking the default back may take it from whatever has it now, never a fixed shortcut.
    if (def.keys) for (const other of clashes(id, def.keys)) if (!other.fixed) custom[other.id] = ''
    save(custom)
  },
  resetAll: () => save({}),
}))

function save(custom: Record<string, string>) {
  useShortcuts.setState({ custom })
  write(custom)
  void syncMenu()
}

/** The keys a shortcut has now ('' when it has none). */
export function keysFor(id: string, custom: Record<string, string> = useShortcuts.getState().custom): string {
  const def = BY_ID.get(id)
  if (!def) return ''
  return def.fixed ? def.keys : (custom[id] ?? def.keys)
}

/** A shortcut's keys as this platform shows them: "⌘1–9" for the tab range. */
export function shortcutLabel(id: string, custom: Record<string, string> = useShortcuts.getState().custom): string {
  const keys = keysFor(id, custom)
  if (!keys) return ''
  const through = BY_ID.get(id)?.through
  return through ? `${keyLabel(keys)}–${through}` : keyLabel(keys)
}

/** "Label (⌘K)", or just the label when the shortcut has no keys. */
export function withKeys(label: string, id: string): string {
  const keys = shortcutLabel(id)
  return keys ? `${label} (${keys})` : label
}

/** Other shortcuts, seen from the same place, that already use these keys (or the press that recorded them). */
export function clashes(id: string, keys: string, custom: Record<string, string> = useShortcuts.getState().custom, press?: KeyboardEvent): ShortcutDef[] {
  const def = BY_ID.get(id)
  if (!def || !keys) return []
  return SHORTCUTS.filter((s) => s.id !== id && scopesOverlap(s.scope, def.scope) && answers(s, keysFor(s.id, custom), keys, press))
}

/** A shortcut needs ⌘ (Ctrl off a Mac) or ⌃, or must be a function key; otherwise it would get in the way of typing. */
export function isValidKeys(keys: string): boolean {
  if (!keys || !validateHotkey(keys).valid) return false
  const p = parseHotkey(keys, KEY_PLATFORM)
  return p.ctrl || (isMac && p.meta) || /^F\d{1,2}$/.test(p.key ?? '')
}

// ── Reading key presses

// Parsed keys, so a key press doesn't parse every shortcut. Keys come from SHORTCUTS and Settings, so
// this stays small; the limit is for a session that records keys all day.
const PARSED = new Map<string, ParsedHotkeyChord>()
function parsed(keys: string): ParsedHotkeyChord {
  let chord = PARSED.get(keys)
  if (!chord) {
    if (PARSED.size >= 256) PARSED.clear()
    chord = parseHotkey(keys, KEY_PLATFORM)
    PARSED.set(keys, chord)
  }
  return chord
}

/** Whether a key press runs these keys. Hotkeys follows the keyboard layout, falls back to the key's place for Cyrillic and the like, leaves AltGr's characters alone and ignores keys an input method is composing. */
export function pressed(e: KeyboardEvent, keys: string): boolean {
  return !!keys && matchesKeyboardEvent(e, parsed(keys), KEY_PLATFORM)
}

/**
 * Whether a key press could be any shortcut. Every one has Ctrl, ⌘ or Alt, or is a function key, so
 * the keys typed into a document skip matching.
 */
export function mayBeShortcut(e: KeyboardEvent): boolean {
  return e.ctrlKey || e.metaKey || e.altKey || /^F\d{1,2}$/.test(e.key)
}

/**
 * Whether a key press may start the slideshow from text on a slide, as F5 does in PowerPoint. Off a
 * Mac, Ctrl+Enter is a key for the text there; on one, ⌘↩ is PowerPoint's own key for the show.
 */
export const playsWhileTyping = (e: KeyboardEvent) => isMac || e.key !== 'Enter'

/** Whether a key press runs a shortcut, in any of its keys. */
export function pressedShortcut(e: KeyboardEvent, id: string): boolean {
  const def = BY_ID.get(id)
  return !!def && bindingsOf(def, keysFor(id)).some((k) => pressed(e, k))
}

/**
 * The shortcut a key press runs where the user is (app shortcuts first). Keys the user picked win
 * over a default that came to use them later.
 */
export function shortcutFor(e: KeyboardEvent, scope: Scope | null): ShortcutDef | undefined {
  const { custom } = useShortcuts.getState()
  let found: ShortcutDef | undefined
  for (const s of SHORTCUTS) {
    if (s.fixed || !(s.scope === 'app' || (!!scope && scopesOverlap(s.scope, scope))) || !pressedShortcut(e, s.id)) continue
    if (s.id in custom) return s
    found ??= s
  }
  return found
}

/** The keys the editor engine itself answers for a built-in shortcut. */
export const engineKeysOf = (def: ShortcutDef) => (def.builtIn ? (def.engineKeys ?? def.keys) : undefined)

/** Whether a built-in shortcut is on the keys its engine answers, so the engine runs it. */
export const engineRuns = (def: ShortcutDef) => !!def.builtIn && engineKeysOf(def) === keysFor(def.id)

/** A built-in engine shortcut whose engine keys this press is, now moved elsewhere: the engine must not see the press. */
export function movedBuiltIn(e: KeyboardEvent, scope: Scope | null): ShortcutDef | undefined {
  if (!scope) return undefined
  return SHORTCUTS.find((s) => s.builtIn && !engineRuns(s) && scopesOverlap(s.scope, scope) && pressed(e, engineKeysOf(s)!))
}

// ── The Mac menu bar runs the app shortcuts it has items for; tell it about changes.

/**
 * App shortcuts left out of the Mac's menu bar (src-tauri/src/menu.rs) to keep it short. The page
 * runs their keys there, as it does everywhere else. scripts/check-menu-shortcuts.mjs checks that
 * every app shortcut is in one or the other.
 */
export const NOT_IN_MENU = new Set([
  'duplicate-tab', 'open-folder', 'open-from-computer', 'close-folder', 'revert', 'version-history', 'password', 'report-render',
  'share', 'reveal', 'convert-file', 'edit-as-word', 'ocr-document', 'copy-markdown', 'bundle-pdf', 'install-cli', 'toggle-explorer',
  'split-view', 'view-read', 'view-split', 'view-write', 'view-cycle', 'typewriter', 'focus-dim', 'toggle-theme', 'change-theme',
])

// Tauri's names for keys Hotkeys names otherwise, and the shifted symbols of a US keyboard.
const ACCELERATOR_KEYS: Record<string, string> = { ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ArrowDown: 'Down' }
const SHIFTED = '~!@#$%^&*()_+{}|:"<>?'
const UNSHIFTED = '`1234567890-=[]\\;\',./'

/** "Mod+Shift+N" as a Tauri menu accelerator, "CmdOrCtrl+Shift+N". */
export function toAccelerator(keys: string): string {
  if (!keys) return ''
  const p = parseHotkey(keys, 'mac')
  // A key recorded by its place, such as [BracketLeft], as the character on that place: [.
  let key = p.code !== undefined ? formatForDisplay(`[${p.code}]` as HotkeyChord, { platform: 'mac' }) : p.key
  let shift = p.shift
  const i = SHIFTED.indexOf(key)
  if (key.length === 1 && i >= 0) {
    key = UNSHIFTED[i]
    shift = true
  }
  const parts = [p.meta && 'CmdOrCtrl', p.ctrl && 'Ctrl', p.alt && 'Alt', shift && 'Shift'].filter(Boolean)
  return [...parts, ACCELERATOR_KEYS[key] ?? key].join('+')
}

/**
 * Rebuild the Mac's menu bar with the current keys. Windows and Linux have no native menu.
 * `paused` takes every shortcut off the menu while Settings records new keys, so pressing ⌘W
 * to try it out doesn't close the tab.
 */
export async function syncMenu({ paused = false } = {}) {
  if (!isTauri || !isMac) return
  const custom = useShortcuts.getState().custom
  const accelerators: Record<string, string> = {}
  for (const s of SHORTCUTS) {
    if (s.scope !== 'app' || s.fixed || NOT_IN_MENU.has(s.id)) continue
    if (paused) accelerators[s.id] = ''
    else if (s.id in custom) accelerators[s.id] = custom[s.id] ? toAccelerator(custom[s.id]) : ''
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_menu_shortcuts', { shortcuts: accelerators }).catch((err) => console.warn('Menu shortcuts', err))
}
