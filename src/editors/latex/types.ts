// What the LaTeX editor (editor.ts, plain DOM) and the component around it (LatexEditor.tsx) give
// each other.

import type { ViewMode } from '../../components/ViewSwitch'
import type { SpellingService } from '../../lib/cmSpelling'

export interface LatexContext {
  /** The file's bytes; null for a new, empty document. */
  bytes: Uint8Array | null
  /** The tab's title. */
  title: string
  /** Call after every change the user makes; Writan marks the tab unsaved and autosaves. */
  onChange(): void
  /** An element in the left sidebar to render into. Writan shows and hides it with ⌘\. */
  sidebar: HTMLElement
  /**
   * Seconds to wait after typing stops before compiling. The user sets it in Settings › General,
   * so read it each time.
   */
  previewDelay(): number
  /** Open a document in a tab of its own, of the kind its name's extension says (a compiled PDF). */
  openDocument(document: { bytes: Uint8Array; name: string }): void
  /**
   * Replaces the contents of the tab `openDocument` opened, without switching to it. Returns
   * false once that tab is closed, saved or edited (it's the user's now), and the editor should
   * stop updating it.
   */
  updateDocument(document: { bytes: Uint8Array; name: string }): boolean
  /** Save bytes to a file the user picks (an export). Resolves false if they cancel. */
  saveFile(file: { bytes: Uint8Array; name: string }): Promise<boolean>
  /** A read-only view of a PDF in `element`, drawn by Writan's own PDF engine. */
  createPdfView(element: HTMLElement): PdfView
  /** The system's TeX. Absent in the browser. */
  tex?: TexService
  /** The spell checker Word documents use. Absent where Writan has none, as in the browser. */
  spelling?: SpellingService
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
  /** False where Writan can't install TeX (a Linux system without apt). */
  canInstall?: boolean
  /** What to run in a terminal there, when Writan knows it. */
  installCommand?: string | null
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

export interface LatexInstance {
  /** The document as it should be saved. */
  getBytes(): Promise<Uint8Array>
  /** The file was just saved. */
  markSaved(): void
  /** The tab was shown (true) or hidden (false). */
  setActive(active: boolean): void
  /** TeX was installed from Settings or the offer, rather than from this editor. */
  texInstalled(): void
  goToLine(line: number): void
  find(): void
  replace(): void
  zoom(direction: 'in' | 'out' | 'reset'): void
  setView(view: ViewMode): void
  /** The tab closed: release everything. */
  destroy(): void
}
