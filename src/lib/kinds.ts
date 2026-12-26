// Every document type Writan opens. Each has its editor in src/editors. All are always on but
// LaTeX, which has a switch in Settings › General (state/latex.ts).

import type { ComponentType } from 'react'
import { FileCode2, FileSpreadsheet, FileText, FileType2, Image as ImageIcon, NotepadText, Presentation, Sheet, Sigma } from 'lucide-react'

/** A document type's id: 'docx', 'pdf', 'latex'… */
export type DocKind = string

export interface KindInfo {
  id: string
  label: string
  short: string
  /** In a sentence: “Open Word, PowerPoint and PDF files.” */
  prose: string
  extensions: string[]
  /** Extensions offered when saving a new document; defaults to `extensions`. */
  saveExtensions?: string[]
  /** CSS custom property used for this kind's accent dot. */
  color: string
  icon: ComponentType<{ size?: number; strokeWidth?: number }>
  untitled: string
  /** The Home screen's “New …” card; none means you can't create one from scratch. */
  create?: { title: string; hint: string }
  /** Whether the sidebar and inspector start open. */
  panels: { left: boolean; right: boolean }
}

/** In the order lists show them. */
export const ALL_KINDS: KindInfo[] = [
  {
    id: 'docx',
    prose: 'Word',
    label: 'Word Document',
    short: 'Document',
    extensions: ['docx', 'docm', 'dotx', 'dotm', 'doc', 'rtf', 'odt'],
    saveExtensions: ['docx', 'dotx'],
    color: 'var(--kind-docx)',
    icon: FileText,
    untitled: 'Untitled Document',
    create: { title: 'New document', hint: 'Word (.docx)' },
    panels: { left: true, right: true },
  },
  {
    id: 'pptx',
    prose: 'PowerPoint',
    label: 'PowerPoint Presentation',
    short: 'Presentation',
    extensions: ['pptx', 'ppt', 'pptm', 'ppsx', 'ppsm', 'potx', 'potm', 'odp'],
    saveExtensions: ['pptx', 'ppsx', 'potx'],
    color: 'var(--kind-pptx)',
    icon: Presentation,
    untitled: 'Untitled Presentation',
    create: { title: 'New presentation', hint: 'PowerPoint (.pptx)' },
    panels: { left: true, right: true },
  },
  {
    id: 'xlsx',
    prose: 'Excel',
    label: 'Excel Workbook',
    short: 'Workbook',
    extensions: ['xlsx', 'xlsm', 'xltx', 'xltm', 'xls', 'xlsb', 'ods'],
    saveExtensions: ['xlsx', 'xltx'],
    color: 'var(--kind-xlsx)',
    icon: FileSpreadsheet,
    untitled: 'Untitled Workbook',
    create: { title: 'New workbook', hint: 'Excel (.xlsx)' },
    panels: { left: true, right: true },
  },
  {
    id: 'csv',
    prose: 'CSV',
    label: 'CSV File',
    short: 'CSV',
    extensions: ['csv', 'tsv'],
    color: 'var(--kind-xlsx)',
    icon: Sheet,
    untitled: 'Untitled',
    panels: { left: false, right: true },
  },
  {
    id: 'pdf',
    prose: 'PDF',
    label: 'PDF Document',
    short: 'PDF',
    extensions: ['pdf'],
    color: 'var(--kind-pdf)',
    icon: FileType2,
    untitled: 'Untitled',
    panels: { left: true, right: true },
  },
  {
    id: 'md',
    prose: 'Markdown',
    label: 'Markdown',
    short: 'Markdown',
    extensions: ['md', 'markdown'],
    color: 'var(--kind-md)',
    icon: FileCode2,
    untitled: 'Untitled Note',
    create: { title: 'New Markdown', hint: 'Notes (.md)' },
    // Markdown is mostly for reading, so its inspector starts hidden.
    panels: { left: true, right: false },
  },
  {
    id: 'txt',
    prose: 'text',
    label: 'Plain Text',
    short: 'Text',
    // A LaTeX document's bibliography, packages and classes are text to edit too.
    extensions: ['txt', 'bib', 'sty', 'cls'],
    color: 'var(--kind-txt)',
    icon: NotepadText,
    untitled: 'Untitled Text',
    create: { title: 'New text file', hint: 'Plain text (.txt)' },
    panels: { left: false, right: false },
  },
  {
    id: 'image',
    prose: 'image',
    label: 'Image',
    short: 'Image',
    extensions: ['png', 'jpg', 'jpeg', 'heic', 'heif', 'webp', 'avif', 'gif', 'bmp', 'tif', 'tiff', 'ico', 'svg', 'emf', 'wmf'],
    color: 'var(--kind-image)',
    icon: ImageIcon,
    untitled: 'Untitled Image',
    panels: { left: false, right: false },
  },
  {
    id: 'latex',
    prose: 'LaTeX',
    label: 'LaTeX Document',
    short: 'LaTeX',
    extensions: ['tex'],
    color: 'var(--kind-latex)',
    icon: Sigma,
    untitled: 'Untitled LaTeX',
    create: { title: 'New LaTeX document', hint: 'LaTeX (.tex)' },
    panels: { left: true, right: false },
  },
]

export const KINDS: Record<DocKind, KindInfo> = Object.fromEntries(ALL_KINDS.map((k) => [k.id, k]))

/** Whether Writan still opens `kind`. Saved sessions can name one that was removed. */
export function isKnownKind(kind: string): boolean {
  return Object.hasOwn(KINDS, kind)
}

export function kindFromPath(path: string): DocKind | null {
  const ext = path.split('.').pop()?.toLowerCase() ?? ''
  for (const info of Object.values(KINDS)) {
    if (info.extensions.includes(ext)) return info.id
  }
  return null
}

export function stripExtension(name: string): string {
  const kind = kindFromPath(name)
  if (!kind) return name
  return name.replace(/\.[^.]+$/, '')
}
