import { ChangeSet } from '@codemirror/state'
import { decodeText, encodeText, type TextEncoding } from './textdecode'

export { decodeText, encodeText, type TextEncoding }

/** Keep untouched line endings when CodeMirror normalizes CRLF and CR to LF. */
export class TextFile {
  revision = 0
  readonly text: string
  private readonly raw: string
  private readonly original: Uint8Array | null
  private readonly malformed: boolean
  private readonly encoding: TextEncoding
  private readonly crlf: number[] = []
  private readonly lineEnding: string
  private changes: ChangeSet

  constructor(bytes: Uint8Array | null, fallback = '') {
    this.original = bytes
    const decoded = bytes ? decodeText(bytes) : { text: fallback, encoding: 'utf-8' as const }
    this.raw = decoded.text
    this.encoding = decoded.encoding
    this.malformed = false
    if (bytes && this.encoding.startsWith('utf-32')) {
      // No TextDecoder reads UTF-32. Clean UTF-32 encodes back to exactly the same bytes.
      const again = encodeText(this.raw, this.encoding).bytes
      this.malformed = again.length !== bytes.length || again.some((b, i) => b !== bytes[i])
    } else if (bytes && this.encoding !== 'windows-1252') {
      const skip = this.encoding === 'utf-8-bom' ? 3 : this.encoding.startsWith('utf-16') ? 2 : 0
      try {
        new TextDecoder(this.encoding === 'utf-8-bom' ? 'utf-8' : this.encoding, { fatal: true }).decode(bytes.subarray(skip))
      } catch {
        this.malformed = true
      }
    }
    let extra = 0
    this.text = this.raw.replace(/\r\n?|\n/g, (ending, offset: number) => {
      if (ending === '\r\n') {
        this.crlf.push(offset - extra)
        extra++
      }
      return '\n'
    })
    this.lineEnding = /\r\n?|\n/.exec(this.raw)?.[0] ?? '\n'
    this.changes = ChangeSet.empty(this.text.length)
  }

  update(changes: ChangeSet) {
    this.changes = this.changes.compose(changes)
    this.revision++
  }

  private rawOffset(pos: number) {
    let lo = 0, hi = this.crlf.length
    while (lo < hi) {
      const mid = (lo + hi) >>> 1
      if (this.crlf[mid] < pos) lo = mid + 1
      else hi = mid
    }
    return pos + lo
  }

  getBytes() {
    const parts: string[] = []
    let pos = 0
    this.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
      parts.push(this.raw.slice(this.rawOffset(pos), this.rawOffset(from)))
      const text = inserted.toString()
      // Undo and replacements that restore the original text restore its line endings too.
      parts.push(text === this.text.slice(from, to)
        ? this.raw.slice(this.rawOffset(from), this.rawOffset(to))
        : text.replace(/\n/g, this.lineEnding))
      pos = to
    }, true)
    parts.push(this.raw.slice(this.rawOffset(pos)))
    const text = parts.join('')
    // Decoders replace malformed sequences. A clean revision must still keep the exact input.
    if (text === this.raw && this.original) return this.original
    if (this.malformed) throw new Error(`This file contains invalid ${this.encoding.startsWith('utf-16') ? 'UTF-16' : this.encoding.startsWith('utf-32') ? 'UTF-32' : 'UTF-8'} bytes. Saving edits would replace them. Undo your edits or repair the file’s encoding before saving.`)
    return encodeText(text, this.encoding).bytes
  }
}
