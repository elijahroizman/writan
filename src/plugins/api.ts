// The contract between Writan and an optional plugin's editor. A plugin's index.js is an ES
// module exporting `apiVersion` and `mount`. It brings its own UI framework and renders into
// the element it is given, so the app and its plugins don't have to share React versions.
// Keep this file free of imports: plugins compile against it too.

/** Bump when the contract changes in a way old plugins can't follow. */
export const PLUGIN_API_VERSION = 1

export type Theme = 'light' | 'dark'

/** Source-and-preview editors (Markdown, LaTeX): the preview, both side by side, or the source. */
export type ViewMode = 'read' | 'split' | 'write'

export interface PluginEditorContext {
  /** The file's bytes; null for a new, empty document. */
  bytes: Uint8Array | null
  /** The tab's title. */
  title: string
  theme: Theme
  /** Call after every change the user makes; Writan marks the tab unsaved and autosaves. */
  onChange(): void
  /** Open a link in the default browser. */
  openExternal(url: string): void
  /** Print this content (an image or a page of HTML) with the system print dialog. */
  print(content: Node): Promise<void>
  /**
   * An element in Writan's left sidebar to render into (a table of contents, say). Only for
   * kinds whose catalog entry has `panels.left`; Writan shows and hides it with ⌘\.
   */
  sidebar?: HTMLElement
  /** Where the file is on disk; null for a new document, and in the browser build. */
  path?: string | null
  /**
   * Seconds to wait after typing stops before rebuilding a slow preview (a LaTeX compile). The
   * user sets it in Settings › General, so read it each time.
   */
  previewDelay?(): number
  /** Open a document in a tab of its own, of the kind its name's extension says (a compiled PDF). */
  openDocument?(document: { bytes: Uint8Array; name: string }): void
  /**
   * Replaces the contents of the tab `openDocument` opened, without switching to it. Returns
   * false once that tab is closed, saved or edited (it's the user's now), and the plugin should
   * stop updating it.
   */
  updateDocument?(document: { bytes: Uint8Array; name: string }): boolean
  /** Save bytes to a file the user picks (an export). Resolves false if they cancel. */
  saveFile?(file: { bytes: Uint8Array; name: string }): Promise<boolean>
  /** Keys as this platform writes them (⇧⌘K on a Mac, Ctrl+Shift+K elsewhere), from a TanStack Hotkeys string ("Mod+Shift+K") or Mac keys ("⇧⌘K"). */
  shortcut?(keys: string): string
  /** A read-only view of a PDF in `element`, drawn by Writan's own PDF engine. */
  createPdfView?(element: HTMLElement): PdfView
  /** The system's TeX, for plugins whose catalog entry lists the `tex` service. */
  tex?: TexService
  /** The spell checker Word documents use. Absent where Writan has none, as in the browser. */
  spelling?: SpellingService
}

export interface SpellingService {
  /** The misspelled words in `text`, with UTF-16 offsets into it. */
  check(text: string): Promise<{ from: number; to: number; word: string }[]>
  /** Shows corrections, Ignore Spelling and Learn Spelling at a point in the window. */
  menu(word: string, x: number, y: number, replace: (correction: string) => void): void
  /** Calls `listener` after a word is learned or ignored. Returns a function that stops it. */
  onChanged(listener: () => void): () => void
}

export interface PdfView {
  /** Shows a PDF, keeping the place and zoom of the one it replaces. Rejects if it can't be read. */
  show(bytes: Uint8Array): Promise<void>
  zoom(direction: 'in' | 'out' | 'reset'): void
  destroy(): void
}

export interface TexStatus {
  installed: boolean
  /** "TeX Live 2026", "MiKTeX 25.12"… */
  distribution?: string
  /** Engines found: pdflatex, xelatex, lualatex. */
  engines: string[]
}

export interface TexResult {
  /** The compiled PDF; null when TeX made none (a fatal error). */
  pdf: Uint8Array | null
  /** TeX's log, to read errors and warnings from. */
  log: string
  /** The file TeX compiled (a copy of the document); the log's errors in the document name it. */
  file: string
}

export interface TexProject {
  /** The document that's compiled: its path, its title and its text. */
  path: string
  title: string
  text: string
  /** This file as the log names it, from the document's folder. */
  file: string
}

export interface TexService {
  status(): Promise<TexStatus>
  /**
   * Compiles `source` as the tab's document. Files it \input s or \includegraphics come from the
   * file's folder (a new document has none). A newer compile supersedes any in-flight or waiting one.
   * With `project`, `source` is that document's, compiled from its own folder.
   */
  compile(source: string, options: { engine: string; project?: TexProject }): Promise<TexResult>
  /**
   * The document this file is part of, when it's a chapter of another: the one its `% !TEX root`
   * names, or that \input s or \include s it. Null when the file is compiled itself. Autosaved
   * changes to the project's open files are saved first, since TeX reads the files on disk.
   */
  project?(text: string): Promise<TexProject | null>
  /** The document's open files with changes that aren't saved, so the last compile didn't have them. */
  unsaved?(): string[]
  /** The labels and citation keys in every file of the document `text`, this file's, is part of. */
  symbols?(text: string): Promise<{ labels: string[]; cites: { key: string; title: string }[] } | null>
  /** Whether a file the last compile read has changed since. */
  stale?(): Promise<boolean>
  /** Reveal this one-based source line in the compiled document, including an open parent document unless `here`. */
  showInPdf?(line: number, options?: { here?: boolean }): Promise<boolean>
  /**
   * Opens a file the compile read, named as the log names it, at a one-based line. Resolves false
   * for one Writan can't open, or that belongs to TeX rather than the document.
   */
  openInput?(file: string, line: number): Promise<boolean>
  /** The text of a file the compile read, named as the log names it. */
  readInput?(file: string): Promise<string | null>
  /** Cancels any in-flight or queued compile for this tab. */
  cancel?(): void
  /**
   * Which of these files TeX doesn't have, looking in the document's folder too: packages and
   * classes by file name (`siunitx.sty`), TeX's programs by name (`biber`).
   */
  missingFiles?(files: string[]): Promise<{ files: string[]; installable: boolean }>
  /** Asks, then installs the packages with these files. Resolves false if they say no. */
  installFiles?(files: string[]): Promise<boolean>
  /** Offers to install TeX (Writan's own dialog). Resolves with the status afterwards. */
  install(): Promise<TexStatus>
}

export interface PluginEditor {
  /** The document as it should be saved. */
  getBytes(): Promise<Uint8Array>
  /** The file was just saved. */
  markSaved?(): void
  setTheme?(theme: Theme): void
  /** The tab was shown (true) or hidden (false). */
  setActive?(active: boolean): void
  goToLine?(line: number): void
  find?(): void
  zoom?(direction: 'in' | 'out' | 'reset'): void
  print?(): Promise<void>
  /**
   * For source-and-preview editors: what each view shows, as the switch's tooltips put it
   * (`{ read: 'Diagram', split: 'Source and diagram', write: 'Source' }`). With this, Writan
   * shows the same view switch as Markdown and its shortcuts (⌘E cycles) call setView.
   */
  views?: Record<ViewMode, string>
  setView?(view: ViewMode): void
  /** The tab closed: release everything. */
  destroy(): void
}

export interface PluginModule {
  apiVersion: number
  mount(element: HTMLElement, context: PluginEditorContext): PluginEditor | Promise<PluginEditor>
}
