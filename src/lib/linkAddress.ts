// What an address in a file's link means. A file can say anything there, so only web and email addresses
// go to the system (`openExternal`), and only files Writan opens itself are opened, in a tab.

import type { SheetsEngine } from '../engine/sheets/engine'
import { kindFromPath } from './kinds'
import { dirname, isWebLink, joinPath } from './platform'

export const SCHEME = /^[a-z][a-z0-9+.-]*:/i
const EMAIL = /^[^\s@/]+@[^\s@/]+\.[^\s@/]+$/
/** `example.com/report.pdf` is on the web, and `reports/2026.pdf` beside the workbook. */
const HOST = /^[^\s/\\]+\.[a-z]{2,}(:\d+)?\//i

/** The address a link gets for what was typed, or null for one Writan wouldn't open. */
export function linkAddress(typed: string, isPlace: (text: string) => boolean): string | null {
  const text = typed.trim()
  if (text.startsWith('#')) return text
  if (text.includes('!') && isPlace(text)) return `#${text}`
  // Not `C:\`, which is a folder.
  if (SCHEME.test(text) && !/^[a-z]:[\\/]/i.test(text)) return isWebLink(text) || filePath(text, null) ? text : null
  if (EMAIL.test(text)) return `mailto:${text}`
  if (kindFromPath(text.split('#')[0]) && !HOST.test(text)) return text
  return `https://${text}`
}

/** The same for a link in a workbook. */
export const addressFor = (typed: string, engine: SheetsEngine) => linkAddress(typed, (text) => engine.doc.findPlace(engine.state.sheet, text).length > 0)

/**
 * The file a link names, from the folder of the workbook at `book`, or null when it isn't one to open.
 * One on another computer (`\\server\share`) isn't: only asking for it can tell that computer who's asking.
 */
export function filePath(address: string, book: string | null): string | null {
  let path = address.split('#')[0]
  const url = /^file:/i.test(path)
  if (url) path = path.replace(/^file:(\/\/(localhost)?(?=\/))?/i, '').replace(/^\/([a-z]:)/i, '$1')
  try {
    path = decodeURIComponent(path)
  } catch {
    // A name with a % in it.
  }
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f]/.test(path) || /^[\\/]{2}/.test(path) || (SCHEME.test(path) && !/^[a-z]:[\\/]/i.test(path))) return null
  if (/^([a-z]:)?[\\/]/i.test(path)) return book?.startsWith('remote:') ? null : path
  if (url) return null
  return book ? joinPath(dirname(book), path) : path
}
