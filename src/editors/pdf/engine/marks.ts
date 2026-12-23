// A mark someone deletes stays in the open document, hidden and with the key REMOVED, so undo
// brings it back exactly as it was: PDFium can't put an annotation it took out back in. What's
// written to a file goes through dropRemoved first, which takes the mark out for good.

import { entries, find, get, objectsOf, readDict, scanDict } from './relink.ts'

/** The key of a mark that was deleted. Its value is the flags it had, or empty when it had none. */
export const REMOVED = 'WritanRemoved'

const SPACE = 0x20
const LIST = 0x5b // [
const LIST_END = 0x5d // ]

/** Calls `fn` with each object the array that starts at `from` refers to, and where it does. */
function eachRef(b: Uint8Array, from: number, to: number, fn: (num: number, start: number, end: number) => void) {
  for (let i = from + 1; i < to && b[i] !== LIST_END; ) {
    if (b[i] === 0x3c && b[i + 1] === 0x3c) {
      // An annotation in the list itself. It isn't a removed one: the worker has a page's made objects before it changes any.
      const d = scanDict(b, i, to)
      if (!d) return
      i = d.end
      continue
    }
    const ref = b[i] >= 0x30 && b[i] <= 0x39 ? /^(\d+)\s+\d+\s+R/.exec(String.fromCharCode(...b.subarray(i, Math.min(to, i + 32)))) : null
    if (ref) fn(Number(ref[1]), i, i + ref[0].length)
    i += ref?.[0].length ?? 1
  }
}

/**
 * In a file PDFium saved, take out the marks that were deleted, in place: spaces where a page
 * lists them and where they say something, so nothing moves. compact.ts then drops what's left
 * of them. A file that can't be read stays as it is, where they're hidden.
 */
export function dropRemoved(b: Uint8Array): void {
  const key = `/${REMOVED}`
  let at = find(b, key)
  // None is left when each removal was undone.
  if (at < 0) return
  const objects = objectsOf(b)
  if (!objects) return
  const removed = new Map<number, { start: number; end: number }>()
  for (; at >= 0; at = find(b, key, at + key.length)) {
    const num = objects.holder(at)
    if (!num || removed.has(num)) continue
    const mark = readDict(b, objects.start(num), b.length)
    if (mark && !mark.stream && get(mark, REMOVED)) removed.set(num, mark)
  }
  if (!removed.size) return
  const taken = new Set<number>()
  for (at = find(b, '/Annots'); at >= 0; at = find(b, '/Annots', at + 7)) {
    const own = /^\s*(\d+) 0 R/.exec(String.fromCharCode(...b.subarray(at + 7, at + 32)))
    const apart = own ? objects.start(Number(own[1])) : 0
    const from = own ? b.indexOf(LIST, apart) : at + 7 + (b[at + 7] === SPACE ? 1 : 0)
    if (apart < 0 || b[from] !== LIST) continue
    const found: [num: number, start: number, end: number][] = []
    eachRef(b, from, b.length, (...ref) => removed.has(ref[0]) && found.push(ref))
    if (!found.length) continue
    // Whether that's a page's list, and not what some text says.
    const page = readDict(b, objects.start(objects.holder(at)), b.length)
    const list = page && entries(page).get('Annots')
    if (!list || page.start + list[0] !== at) continue
    for (const [num, start, end] of found) {
      b.fill(SPACE, start, end)
      taken.add(num)
    }
  }
  for (const num of taken) {
    const mark = removed.get(num)!
    b.fill(SPACE, mark.start + 2, mark.end - 2)
  }
}
