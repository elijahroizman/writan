// File types Writan opens converted: older Office formats and other apps'. The document on screen is
// the new one, in memory. The first save writes it beside the file it came from, which stays as it is.

import type { OldFormat } from '../engine/import/format'
import { oldFormatOf } from '../engine/import/format'
import { engineKindOf } from '../engine/kind'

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
}

/** What a conversion leaves out, for the note in the document's footer. */
export const LEFT_OUT: Readonly<Record<OldFormat, string>> = {
  doc: 'Macros are left out, and embedded objects are pictures.',
  rtf: 'Embedded objects are pictures.',
  odt: 'Macros are left out, and charts and embedded objects are pictures.',
  xls: 'Macros are left out, and PivotTables no longer update.',
  xlsb: 'Macros are left out, and PivotTables no longer update.',
  ods: 'Macros are left out, and PivotTables no longer update.',
  ppt: 'Animations, transitions, sounds and macros are left out, and embedded charts and objects are pictures.',
  odp: 'Animations, transitions, sounds and macros are left out, and embedded charts and objects are pictures.',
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
  if (!tab.path) return null
  const ext = extensionOf(tab.path)
  if (isOld(ext)) return ext
  // An editor that has read the file lets its bytes go, and keeps what they said.
  const kind = tab.bytes && engineKindOf(tab.kind)
  return kind ? oldFormatOf(tab.bytes!, kind) : (tab.importedFrom ?? null)
}

/** `path` with the extension its document is saved with, and a number when `n` is over 1: `Report 2.docx`. */
export function newName(path: string, format: OldFormat, n = 1): string {
  const stem = path.slice(0, path.length - extensionOf(path).length - 1)
  return `${stem}${n > 1 ? ` ${n}` : ''}.${SAVED_AS[format]}`
}
