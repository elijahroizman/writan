// The pictures a Markdown note shows, read for its Word or PDF copy: files beside the note
// (`![alt](attachments/diagram.png)`) and `data:` pictures. Web addresses are left out, so
// exporting a note never goes online. The conversion worker puts them in the Word document.

import { rasterDimensions, sniffPicture } from './images/formats'
import * as platform from './platform'
import { onSameMachine } from './remote'

export interface NotePicture {
  /** As the note writes it. */
  src: string
  type: string
  width: number
  height: number
  bytes: Uint8Array
}

/** Only pictures: a note mustn't make the app read /dev/zero or a huge file. */
const IMAGE_EXT = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg|tiff?|heic)$/i
const MAX_PICTURES = 100
const MAX_BYTES = 25 * 1024 * 1024
const WORD_READY = new Set(['png', 'jpeg', 'gif'])

function sources(markdown: string): string[] {
  const found = new Set<string>()
  for (const m of markdown.matchAll(/!\[[^\]\n]*\]\(\s*(<[^>\n]+>|[^\s)]+)[^)\n]*\)/g)) {
    found.add(m[1].replace(/^<|>$/g, ''))
    if (found.size >= MAX_PICTURES) break
  }
  return [...found]
}

function decodeUri(s: string) {
  try {
    return decodeURI(s)
  } catch {
    return s
  }
}

/** `C:/` or `C:\`, whose backslash the Markdown renderer encodes. It isn't an address's scheme. */
export const DRIVE = /^[a-z]:([\\/]|%5c)/i

/**
 * The file a picture's address in a note names, from the note's folder, or null when it isn't one to
 * read. One on another computer (`//server/share`) isn't: on Windows, only asking for it signs in there.
 */
export function picturePath(src: string, notePath: string): string | null {
  const path = decodeUri(src)
  // Windows also reaches servers through `\??\UNC\`, which `..` can leave at the start.
  if (/^[\\/]{2}|(^|[\\/])\?\?([\\/]|$)/.test(path)) return null
  return path.startsWith('/') || DRIVE.test(path) ? onSameMachine(notePath, path) : platform.joinPath(platform.dirname(notePath), path)
}

async function read(src: string, notePath: string | null): Promise<Uint8Array | null> {
  const data = /^data:image\/[\w.+-]+;base64,(.*)$/i.exec(src)
  if (data) return Uint8Array.from(atob(data[1]), (c) => c.charCodeAt(0))
  if ((/^[a-z][\w+.-]*:/i.test(src) && !DRIVE.test(src)) || !notePath || notePath.startsWith('browser:')) return null
  const path = picturePath(src, notePath)
  if (!path || !IMAGE_EXT.test(path)) return null
  const stat = await platform.pathStat(path)
  if (stat && (!stat.exists || stat.size > MAX_BYTES)) return null
  const bytes = await platform.readFile(path)
  return bytes.length <= MAX_BYTES ? bytes : null
}

/** Each picture `markdown` shows that can be read, as PNG, JPEG or GIF. One that can't be read is left out. */
export async function notePictures(markdown: string, notePath: string | null, signal?: AbortSignal): Promise<NotePicture[]> {
  const out: NotePicture[] = []
  for (const src of sources(markdown)) {
    signal?.throwIfAborted()
    try {
      let bytes = await read(src, notePath)
      if (!bytes) continue
      const format = sniffPicture(bytes)
      if (format && WORD_READY.has(format)) {
        const size = rasterDimensions(bytes, format)
        if (size) out.push({ src, type: `image/${format}`, ...size, bytes })
        continue
      }
      // Word shows only these, so a WebP, SVG or HEIC goes in as PNG or JPEG, as a picture put in a document does.
      const { toPngOrJpeg } = await import('./images/decode')
      const converted = await toPngOrJpeg(bytes, src)
      bytes = converted.bytes
      out.push({ src, type: converted.type, width: converted.width, height: converted.height, bytes })
    } catch {
      // A missing or unreadable picture shows as its alt text.
    }
  }
  return out
}
