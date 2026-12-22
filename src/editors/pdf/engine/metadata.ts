// PDFium writes XMP metadata streams its own way: it drops the /Filter of a compressed one but
// leaves its bytes compressed, and it writes the ones in an encrypted file without encryption.
// Either way no reader understands them, and the second leaves them readable without the password.
// It knows them by their /Type, so they have another one while PDFium has the file, which makes
// it write them like any other stream, and get their own back in what it saves.

import { get, scanDict } from './relink.ts'

const TYPE = '/Metadata'
/** Stands in for TYPE. As long, so nothing in the file moves. */
const HIDDEN = '/WritanMD'

const startsWith = (b: Uint8Array, at: number, s: string) => {
  for (let i = 0; i < s.length; i++) if (b[at + i] !== s.charCodeAt(i)) return false
  return true
}

/** Where `word` is in the file from `from` on, or -1. `rare` is the place in it of its least common letter, which is what's looked for. */
function find(b: Uint8Array, word: string, rare: number, from = 0): number {
  const c = word.charCodeAt(rare)
  for (let i = b.indexOf(c, from + rare); i !== -1; i = b.indexOf(c, i + 1)) if (startsWith(b, i - rare, word)) return i - rare
  return -1
}

/** The dictionary of the stream object that has the name at `at` in it, or null. */
function streamDict(b: Uint8Array, at: number) {
  // Metadata dictionaries are short, and the object's heading is just before.
  for (let i = at - 1; i > Math.max(0, at - 1024); i--) {
    if (!startsWith(b, i, 'obj')) continue
    i += 3
    while (b[i] <= 0x20) i++
    const d = startsWith(b, i, '<<') ? scanDict(b, i, Math.min(b.length, at + 1024)) : null
    if (!d || d.end < at) return null
    let end = d.end
    while (b[end] <= 0x20) end++
    return startsWith(b, end, 'stream') ? d : null
  }
  return null
}

/**
 * Hide the metadata PDFium would damage, in place, before it opens the file. Returns whether there
 * was any. Metadata after an attached PDF that's readable in the file is left alone: it could be the
 * attachment's own, which PDFium compresses, so showMetadata wouldn't find it.
 */
export function hideMetadata(b: Uint8Array): boolean {
  let at = find(b, TYPE, 1)
  if (at < 0) return false
  // An encrypted file can leave its metadata out of the encryption, and PDFium gets that right.
  const encrypted = find(b, '/Encrypt', 1) >= 0
  if (encrypted && /\/EncryptMetadata\s+false/.test(around(b, '/EncryptMetadata'))) return false
  const header = encrypted ? -1 : find(b, '%PDF-', 0)
  const attached = header < 0 ? -1 : find(b, '%PDF-', 0, header + 5)
  let hidden = false
  for (; at >= 0 && (attached < 0 || at < attached); at = find(b, TYPE, 1, at + 1)) {
    const d = streamDict(b, at)
    if (!d || get(d, 'Type')?.mask !== TYPE || get(d, 'Subtype')?.mask !== '/XML') continue
    if (!encrypted && !get(d, 'Filter')) continue
    // The name found is the /Type's value, not another key's.
    if (!/\/Type\s*$/.test(String.fromCharCode(...b.subarray(at - 12, at)))) continue
    for (let i = 0; i < HIDDEN.length; i++) b[at + i] = HIDDEN.charCodeAt(i)
    hidden = true
  }
  return hidden
}

/** The file's text where `word` is, or ''. */
function around(b: Uint8Array, word: string): string {
  const at = find(b, word, 1)
  return at < 0 ? '' : String.fromCharCode(...b.subarray(at, at + 40))
}

/** Undo hideMetadata in a file PDFium saved, in place. */
export function showMetadata(b: Uint8Array): void {
  for (let at = find(b, HIDDEN, 1); at >= 0; at = find(b, HIDDEN, 1, at + 1)) {
    for (let i = 0; i < TYPE.length; i++) b[at + i] = TYPE.charCodeAt(i)
  }
}
