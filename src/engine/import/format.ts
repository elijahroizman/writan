// Which older or other app's format a file is, from what's in it.

import type { EngineKind } from '../kind'
import { isProtected } from '../../lib/officeTypes'
import { zipEntries } from '../../lib/zip'

/** By their extensions. */
export type OldFormat = 'doc' | 'rtf' | 'odt' | 'xls' | 'xlsb' | 'ods' | 'ppt' | 'odp'

/** A compound document, the container Office's formats before 2007 use. */
const isCompound = (b: Uint8Array) => b[0] === 0xd0 && b[1] === 0xcf && b[2] === 0x11 && b[3] === 0xe0

const COMPOUND = { word: 'doc', sheets: 'xls', slides: 'ppt' } as const
const OPEN_DOCUMENT = { word: 'odt', sheets: 'ods', slides: 'odp' } as const

function find(bytes: Uint8Array, kind: EngineKind): OldFormat | null {
  if (bytes.length < 8) return null
  // A current file with a password is in the same container, and is opened first (lib/protection.ts).
  if (isCompound(bytes)) return isProtected(bytes) ? null : COMPOUND[kind]
  if (kind === 'word' && String.fromCharCode(...bytes.subarray(0, 5)) === '{\\rtf') return 'rtf'
  // Word 2 and 6, and Excel 2 to 4, whose files have no container. Their converters say what they can't open.
  if (kind === 'word' && bytes[1] === 0xa5 && (bytes[0] === 0xdb || bytes[0] === 0xdc)) return 'doc'
  if (kind === 'sheets' && bytes[0] === 9 && [0, 2, 4, 8].includes(bytes[1]) && [4, 6, 8, 16].includes(bytes[2]) && bytes[3] === 0) return 'xls'
  if (bytes[0] !== 0x50 || bytes[1] !== 0x4b) return null
  const names = new Set(zipEntries(bytes)?.map((e) => e.name))
  if (names.has('content.xml')) return OPEN_DOCUMENT[kind]
  return kind === 'sheets' && names.has('xl/workbook.bin') ? 'xlsb' : null
}

/** Each file's format once it's known: the note in a document's footer asks on every render. */
const known = new WeakMap<Uint8Array, OldFormat | null>()

/** The format of a file opened in this engine, or null when the engine reads it as it is. */
export function oldFormatOf(bytes: Uint8Array, kind: EngineKind): OldFormat | null {
  let format = known.get(bytes)
  if (format === undefined) known.set(bytes, (format = find(bytes, kind)))
  return format
}
