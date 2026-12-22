// Reads a zip's list of files without unpacking it, for the few questions Writan asks an Office
// file before (or without) an engine. The engines have their own reader.

/** What JSZip's `internalStream` gives, which its types leave out. */
interface JSZipStream {
  on(event: 'data', fn: (part: Uint8Array) => void): void
  on(event: 'error', fn: (err: Error) => void): void
  on(event: 'end', fn: () => void): void
  resume(): void
  pause(): void
}

export interface ZipEntry {
  name: string
  /** 0 is stored, 8 is deflated. */
  method: number
  compressedSize: number
  /** Where its local header starts. */
  offset: number
}

/** A zip's entries, from its central directory; null when the bytes aren't a zip it can read. */
export function zipEntries(bytes: Uint8Array): ZipEntry[] | null {
  if (bytes.length < 22 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  // The end-of-central-directory record: the last 22 bytes, before a comment of up to 64 KB.
  let end = -1
  for (let i = bytes.length - 22; i >= Math.max(0, bytes.length - 22 - 0xffff); i--) {
    if (view.getUint32(i, true) === 0x06054b50) {
      end = i
      break
    }
  }
  if (end < 0) return null
  const entries: ZipEntry[] = []
  const decoder = new TextDecoder()
  let at = view.getUint32(end + 16, true)
  for (let n = view.getUint16(end + 10, true); n > 0 && at + 46 <= bytes.length; n--) {
    if (view.getUint32(at, true) !== 0x02014b50) return null
    const nameLength = view.getUint16(at + 28, true)
    entries.push({
      name: decoder.decode(bytes.subarray(at + 46, at + 46 + nameLength)).replace(/^\//, ''),
      method: view.getUint16(at + 10, true),
      compressedSize: view.getUint32(at + 20, true),
      offset: view.getUint32(at + 42, true),
    })
    at += 46 + nameLength + view.getUint16(at + 30, true) + view.getUint16(at + 32, true)
  }
  return entries
}

/** The most text `zipText` unpacks: a list of a file's parts is a few KB, and a bad zip can say anything. */
const MAX_TEXT = 8 * 1024 * 1024

/** The text of a stream of bytes; null when there's more than `MAX_TEXT`. */
async function textOf(stream: ReadableStream<Uint8Array>): Promise<string | null> {
  const reader = stream.getReader()
  const decoder = new TextDecoder()
  let text = ''
  let size = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) return text + decoder.decode()
    size += value.length
    if (size > MAX_TEXT) {
      void reader.cancel().catch(() => {})
      return null
    }
    text += decoder.decode(value, { stream: true })
  }
}

/** One entry's text; null when it can't be unpacked, or is far bigger than the parts this reads. */
export async function zipText(bytes: Uint8Array, entry: ZipEntry): Promise<string | null> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  if (entry.offset + 30 > bytes.length || view.getUint32(entry.offset, true) !== 0x04034b50) return null
  const start = entry.offset + 30 + view.getUint16(entry.offset + 26, true) + view.getUint16(entry.offset + 28, true)
  const data = bytes.slice(start, start + entry.compressedSize)
  if (entry.method === 0) return new TextDecoder().decode(data)
  if (entry.method !== 8) return null
  try {
    return await textOf(new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate-raw')))
  } catch {
    // Browsers from before 2023 don't have it for a zip's kind of compression.
  }
  try {
    const { default: JSZip } = await import('jszip')
    const file = (await JSZip.loadAsync(bytes)).file(entry.name)
    if (!file) return null
    return await textOf(
      new ReadableStream<Uint8Array>({
        start(controller) {
          const parts = (file as unknown as { internalStream(type: 'uint8array'): JSZipStream }).internalStream('uint8array')
          let size = 0
          parts.on('data', (part) => {
            controller.enqueue(part)
            size += part.length
            if (size > MAX_TEXT) parts.pause()
          })
          parts.on('error', (err) => controller.error(err))
          parts.on('end', () => controller.close())
          parts.resume()
        },
      }),
    )
  } catch {
    return null
  }
}
