// File types Writan opens but doesn't write: older Office formats and other apps', and pictures that
// aren't PNG or JPEG. The first save writes a new file beside the one it came from, which stays as it is.

import type { OldFormat as OldDocument } from '../engine/import/format'
import { oldFormatOf } from '../engine/import/format'
import { engineKindOf } from '../engine/kind'
import { PICTURE_EXTENSIONS, sniffPicture, type PictureFormat } from './images/formats'

export type OldFormat = OldDocument | Exclude<PictureFormat, 'png' | 'jpeg'> | 'heif' | 'tif'

/** What each is saved as. */
const SAVED_AS: Readonly<Record<OldFormat, string>> = {
  doc: 'docx',
  rtf: 'docx',
  odt: 'docx',
  xls: 'xlsx',
  xlsb: 'xlsx',
  ods: 'xlsx',
  ppt: 'pptx',
  odp: 'pptx',
  // As `writtenAs` in lib/images/formats.ts.
  heic: 'jpg',
  heif: 'jpg',
  webp: 'png',
  avif: 'png',
  gif: 'png',
  bmp: 'png',
  tif: 'png',
  tiff: 'png',
  ico: 'png',
  svg: 'png',
  emf: 'png',
  wmf: 'png',
}

/** What a conversion leaves out, for the note in the document's footer. */
export const LEFT_OUT: Readonly<Partial<Record<OldFormat, string>>> = {
  doc: 'Macros are left out, and embedded objects are pictures.',
  rtf: 'Embedded objects are pictures.',
  odt: 'Macros are left out, and charts and embedded objects are pictures.',
  xls: 'Macros are left out, and PivotTables no longer update.',
  xlsb: 'Macros are left out, and PivotTables no longer update.',
  ods: 'Macros are left out, and PivotTables no longer update.',
  ppt: 'Animations, transitions, sounds and macros are left out, and embedded charts and objects are pictures.',
  odp: 'Animations, transitions, sounds and macros are left out, and embedded charts and objects are pictures.',
  gif: 'Only the first frame is saved.',
  tif: 'Only the first page is saved.',
  tiff: 'Only the first page is saved.',
}

const extensionOf = (path: string) => /\.([^./\\]+)$/.exec(path)?.[1].toLowerCase() ?? ''
const isOld = (ext: string): ext is OldFormat => Object.hasOwn(SAVED_AS, ext)

/** The extension a file at `path` is saved with once it's edited (`docx` for a `.doc`), or null when it keeps its own. */
export function savedAs(path: string): string | null {
  const ext = extensionOf(path)
  return isOld(ext) ? SAVED_AS[ext] : null
}

/**
 * The format a tab's document was converted from, until it's saved as a file of its own. It goes by the
 * file's name, or by what's in it when that's older than its name says (a `.doc` renamed `.docx`).
 */
export function convertedFrom(tab: { kind: string; path: string | null; bytes: Uint8Array | null; importedFrom?: OldFormat }): OldFormat | null {
  if (!tab.path || tab.kind === 'csv') return null
  const ext = extensionOf(tab.path)
  if (isOld(ext)) return ext
  // The bytes aren't always the file's: an editor lets those go once it has read them, and sharing,
  // recovery and a copy of the tab bring converted ones. What the file's said is kept for that.
  if (tab.kind === 'image') {
    const format = tab.bytes && sniffPicture(tab.bytes)
    return format && isOld(format) ? format : (tab.importedFrom ?? null)
  }
  const kind = engineKindOf(tab.kind)
  return (tab.bytes && kind && oldFormatOf(tab.bytes, kind)) || (tab.importedFrom ?? null)
}

/** `path` with the extension its document is saved with, and a number when `n` is over 1: `Report 2.docx`. */
export function newName(path: string, format: OldFormat, n = 1): string {
  const stem = path.replace(/\.[^./\\]+$/, '')
  // Never its own file, for one whose name has the new extension already.
  if (n === 1 && `${stem}.${SAVED_AS[format]}` === path) n = 2
  return `${stem}${n > 1 ? ` ${n}` : ''}.${SAVED_AS[format]}`
}

/** The extensions Save As offers for a picture, the suggested one first: its own, unless it has edits its format can't take. */
export function pictureExtensions(tab: { path: string | null; bytes: Uint8Array | null; dirty: boolean }): string[] {
  const own = tab.path ? extensionOf(tab.path) : PICTURE_EXTENSIONS[(tab.bytes && sniffPicture(tab.bytes)) || 'png'][0]
  return [...new Set([tab.dirty && isOld(own) ? SAVED_AS[own] : own, 'png', 'jpg'])]
}
