// Text files are saved in the encoding they were opened in: UTF-8 (with its byte-order mark if it
// had one), UTF-16 or UTF-32 with a byte-order mark, or Windows-1252 for bytes that aren't UTF-8 (older
// Windows files, Latin-1). Decoding as UTF-8 regardless turned every such character into  and
// saving wrote the  back. Windows-1252 maps all 256 bytes, so even binary bytes round-trip.

export type TextEncoding = 'utf-8' | 'utf-8-bom' | 'utf-16le' | 'utf-16be' | 'utf-32le' | 'utf-32be' | 'windows-1252'

function decodeUtf32(bytes: Uint8Array, littleEndian: boolean): string {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let out = ''
  for (let i = 4; i + 4 <= bytes.byteLength; i += 4) {
    const cp = view.getUint32(i, littleEndian)
    out += cp <= 0x10ffff && (cp < 0xd800 || cp > 0xdfff) ? String.fromCodePoint(cp) : '\ufffd'
  }
  if ((bytes.byteLength - 4) % 4 !== 0) out += '\ufffd'
  return out
}

/**
 * Whether `bytes` beginning with `FF FE 00 00` should be treated as UTF-32LE (either valid
 * UTF-32LE, or truncated/malformed UTF-32LE rather than a UTF-16LE file starting with U+0000).
 * A truncated UTF-32LE file like `FF FE 00 00 41 00 00 00 42 00` has a zero upper 16-bit half-word
 * on its first scalar after the BOM (`b[6] === 0 && b[7] === 0`); decoding it as UTF-32LE lets
 * `TextFile` detect the truncation as malformed and block a silent lossy save.
 */
function isUtf32Le(bytes: Uint8Array): boolean {
  if (bytes.byteLength === 4) return true
  if (bytes.byteLength >= 8 && bytes[6] === 0x00 && bytes[7] === 0x00 && (bytes[4] !== 0x00 || bytes[5] !== 0x00)) {
    return true
  }
  if (bytes.byteLength % 4 !== 0) return false
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  for (let i = 4; i < bytes.byteLength; i += 4) {
    const cp = view.getUint32(i, true)
    if (cp > 0x10ffff || (cp >= 0xd800 && cp <= 0xdfff)) return false
  }
  return true
}

export function decodeText(bytes: Uint8Array): { text: string; encoding: TextEncoding } {
  const b = bytes
  if (b.length >= 3 && b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf) return { text: new TextDecoder('utf-8', { ignoreBOM: true }).decode(b.subarray(3)), encoding: 'utf-8-bom' }
  // UTF-32LE (FF FE 00 00) starts with the same two bytes as UTF-16LE (FF FE), so check it first.
  if (b.length >= 4 && b[0] === 0xff && b[1] === 0xfe && b[2] === 0x00 && b[3] === 0x00 && isUtf32Le(b)) return { text: decodeUtf32(b, true), encoding: 'utf-32le' }
  if (b.length >= 4 && b[0] === 0x00 && b[1] === 0x00 && b[2] === 0xfe && b[3] === 0xff) return { text: decodeUtf32(b, false), encoding: 'utf-32be' }
  if (b.length >= 2 && b[0] === 0xff && b[1] === 0xfe) return { text: new TextDecoder('utf-16le', { ignoreBOM: true }).decode(b.subarray(2)), encoding: 'utf-16le' }
  if (b.length >= 2 && b[0] === 0xfe && b[1] === 0xff) return { text: new TextDecoder('utf-16be', { ignoreBOM: true }).decode(b.subarray(2)), encoding: 'utf-16be' }
  try {
    return { text: new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(b), encoding: 'utf-8' }
  } catch {
    return { text: new TextDecoder('windows-1252').decode(b), encoding: 'windows-1252' }
  }
}

let cp1252: Map<number, number> | null = null

/**
 * The text in `encoding`. Windows-1252 text with a character it has no byte for (an emoji typed
 * in) is saved as UTF-8 instead, so nothing typed is lost; `encoding` says which was used.
 */
export function encodeText(text: string, encoding: TextEncoding): { bytes: Uint8Array; encoding: TextEncoding } {
  switch (encoding) {
    case 'utf-8':
      return { bytes: new TextEncoder().encode(text), encoding }
    case 'utf-8-bom': {
      const body = new TextEncoder().encode(text)
      const bytes = new Uint8Array(body.length + 3)
      bytes.set([0xef, 0xbb, 0xbf])
      bytes.set(body, 3)
      return { bytes, encoding }
    }
    case 'utf-16le':
    case 'utf-16be': {
      const bytes = new Uint8Array(2 + text.length * 2)
      const view = new DataView(bytes.buffer)
      const le = encoding === 'utf-16le'
      view.setUint16(0, 0xfeff, le)
      for (let i = 0; i < text.length; i++) view.setUint16(2 + i * 2, text.charCodeAt(i), le)
      return { bytes, encoding }
    }
    case 'utf-32le':
    case 'utf-32be': {
      const cps = Array.from(text, (c) => c.codePointAt(0)!)
      const bytes = new Uint8Array(4 + cps.length * 4)
      const view = new DataView(bytes.buffer)
      const le = encoding === 'utf-32le'
      view.setUint32(0, 0x0000feff, le)
      for (let i = 0; i < cps.length; i++) view.setUint32(4 + i * 4, cps[i], le)
      return { bytes, encoding }
    }
    case 'windows-1252': {
      if (!cp1252) {
        const all = new TextDecoder('windows-1252').decode(Uint8Array.from({ length: 256 }, (_, i) => i))
        cp1252 = new Map([...all].map((c, i) => [c.charCodeAt(0), i]))
      }
      const bytes = new Uint8Array(text.length)
      for (let i = 0; i < text.length; i++) {
        const byte = cp1252.get(text.charCodeAt(i))
        if (byte === undefined) return encodeText(text, 'utf-8')
        bytes[i] = byte
      }
      return { bytes, encoding }
    }
  }
}
