// A picture pasted into a Markdown note, saved as a file near the note. The file goes to the
// computer the note is on: a `remote:` note's folder is a `remote:` path too (lib/remote.ts).

import { pictureFormat, PICTURE_EXTENSIONS, type PictureFormat } from './images/formats'
import { pictureSources } from './markdownPictures'
import * as platform from './platform'

/** Folders in a note's own folder that pictures go in, the first one found first. */
const PICTURE_FOLDERS = ['attachments', 'images', 'assets', 'media', 'img']
/** Formats the Read view and other Markdown apps show as they are. The rest are saved as PNG or JPEG. */
const KEPT = new Set<PictureFormat | null>(['png', 'jpeg', 'gif', 'webp', 'avif', 'svg'])

export interface PastedPicture {
  bytes: Uint8Array
  type: string
}

/**
 * The pictures to save from a paste, or null when it's for the editor. Text wins: a copy from Word
 * or a web page holds both, and pastes as text.
 */
export function pastedPictures(data: DataTransfer | null): Promise<PastedPicture[]> | null {
  // Without the app there are no files to write, only downloads.
  if (!platform.isTauri || !data || data.getData('text/plain') || data.getData('text/uri-list')) return null
  const files = Array.from(data.files).filter((f) => f.type.startsWith('image/'))
  if (files.length) return Promise.all(files.map(async (f) => ({ bytes: new Uint8Array(await f.arrayBuffer()), type: f.type })))
  if (!platform.isLinux) return null
  return platform.clipboardPicture().then((bytes) => (bytes.length ? [{ bytes, type: 'image/png' }] : []))
}

/**
 * The folder for a new picture, and how the note's links write it: the one the note's pictures are
 * already in, one with a usual name, or the note's own. Only folders inside the note's own.
 */
async function pictureFolder(dir: string, markdown: string): Promise<{ path: string; link: string }> {
  const linked = new Set<string>()
  for (const src of pictureSources(markdown)) {
    const folder = src.slice(0, Math.max(0, src.lastIndexOf('/')))
    if (!folder || /^([a-z][\w+.-]*:|\/)|\\/i.test(folder)) continue
    let plain = folder
    try {
      plain = decodeURI(folder)
    } catch {
      // A stray % stays as it is.
    }
    if (plain.split(/[\\/]/).includes('..') || plain === '.') continue
    if (linked.has(folder)) continue
    linked.add(folder)
    const path = platform.joinPath(dir, plain)
    if (await platform.isDirectory(path)) return { path, link: `${folder.replace(/[ ()]/g, (c) => ({ ' ': '%20', '(': '%28', ')': '%29' })[c]!)}/` }
  }
  const folders = (await platform.listDir(dir).catch(() => [])).filter((e) => e.isDir).map((e) => e.name)
  for (const name of PICTURE_FOLDERS) {
    const found = folders.find((f) => f.toLowerCase() === name)
    if (found) return { path: platform.joinPath(dir, found), link: `${found}/` }
  }
  return { path: dir, link: '' }
}

/** `2026-12-22-111455`, in local time. */
function stamp(now: Date): string {
  const two = (n: number) => String(n).padStart(2, '0')
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}-${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`
}

/** Saves a picture for the note at `notePath`, never over another file. Returns its link's address. */
export async function savePastedPicture(notePath: string, markdown: string, picture: PastedPicture): Promise<string> {
  let { bytes } = picture
  let format = pictureFormat(bytes, picture.type)
  if (!KEPT.has(format)) {
    const { toPngOrJpeg } = await import('./images/decode')
    const converted = await toPngOrJpeg(bytes, picture.type)
    bytes = converted.bytes
    format = converted.type === 'image/png' ? 'png' : 'jpeg'
  }
  const folder = await pictureFolder(platform.dirname(notePath), markdown)
  const name = `pasted-${stamp(new Date())}`
  for (let n = 1; ; n++) {
    const file = `${name}${n > 1 ? `-${n}` : ''}.${PICTURE_EXTENSIONS[format!][0]}`
    const path = platform.joinPath(folder.path, file)
    if (await platform.pathExists(path)) continue
    try {
      await platform.writeFile(path, bytes, { noClobber: true })
      return folder.link + file
    } catch (err) {
      // Another file took the name in the meantime: try the next one.
      if (!(await platform.pathExists(path))) throw err
    }
  }
}
