import type { DocKind } from './kinds'

export type ConvertFormat = 'pdf' | 'docx' | 'xlsx' | 'csv' | 'jpg' | 'png'

/** The format a picture converts to: JPG, or PNG when it has see-through parts. */
export type PictureFormat = 'jpg' | 'png'

export interface ConvertTarget {
  format: ConvertFormat
  label: string
  hint: string
  extension: string
}

export const TARGET_INFO: Record<ConvertFormat, Omit<ConvertTarget, 'format'>> = {
  pdf: { label: 'PDF', hint: 'Pages to print or send', extension: 'pdf' },
  docx: { label: 'Word (.docx)', hint: 'Editable Word document', extension: 'docx' },
  xlsx: { label: 'Excel (.xlsx)', hint: 'Spreadsheet workbook', extension: 'xlsx' },
  csv: { label: 'CSV (.csv)', hint: 'Comma-separated values', extension: 'csv' },
  jpg: { label: 'JPG (.jpg)', hint: 'A picture any app opens', extension: 'jpg' },
  png: { label: 'PNG (.png)', hint: 'Keeps the see-through parts', extension: 'png' },
}

// Only conversions into a format made for the content. A picture's JPG or PNG depends on the
// picture, so its editor adds it (`targetsForKind`'s `picture`).
const TARGETS_BY_KIND: Record<string, ConvertFormat[]> = {
  docx: ['pdf'],
  pptx: ['pdf'],
  xlsx: ['pdf', 'csv'],
  csv: ['pdf', 'xlsx'],
  md: ['pdf', 'docx'],
  txt: ['pdf', 'docx'],
  pdf: ['docx'],
  image: ['pdf'],
}

/** Whether converting a `kind` tab to `format` recognizes its text: a PDF's scanned pages, for Word. */
export function usesOcr(kind: DocKind, format: ConvertFormat): boolean {
  return kind === 'pdf' && format === 'docx'
}

/** Target formats a tab of `kind` can be converted to in one click. `picture`: what a picture converts to, if anything. */
export function targetsForKind(kind: DocKind, picture?: PictureFormat | null): ConvertTarget[] {
  const list = [...(TARGETS_BY_KIND[kind] ?? [])]
  if (kind === 'image' && picture) list.push(picture)
  return list.map((format) => ({
    format,
    ...TARGET_INFO[format],
    ...(usesOcr(kind, format) ? { hint: 'Editable text, pictures and tables; scanned pages are read with offline OCR' } : {}),
  }))
}

/** Whether a tab can be copied as clean Markdown. */
export function canExportMarkdown(kind: DocKind): boolean {
  return kind === 'docx' || kind === 'pptx' || kind === 'xlsx' || kind === 'csv' || kind === 'pdf' || kind === 'md' || kind === 'txt'
}

/** Whether a tab can be included in a bundled PDF. */
export function canIncludeInPdfBundle(kind: DocKind): boolean {
  return kind === 'pdf' || kind === 'docx' || kind === 'pptx' || kind === 'xlsx' || kind === 'csv' || kind === 'md' || kind === 'txt' || kind === 'image'
}
