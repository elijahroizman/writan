// A mark someone deletes stays in the open document, hidden and with the key REMOVED, so undo
// brings it back exactly as it was: PDFium can't put an annotation it took out back in. What's
// written to a file goes through dropRemoved first, which takes the mark out for good.

import { entries, get, parse, readDict, refOf, scanDict } from './relink.ts'

/** The key of a mark that was deleted. Its value is the flags it had, or empty when it had none. */
export const REMOVED = 'WritanRemoved'

const SPACE = 0x20
const LIST = 0x5b // [
const LIST_END = 0x5d // ]

/** Calls `fn` with each object the array that starts at `from` refers to, and where it does. */
function eachRef(b: Uint8Array, from: number, to: number, fn: (num: number, start: number, end: number) => void) {
  for (let i = from + 1; i < to && b[i] !== LIST_END; ) {
    if (b[i] === 0x3c && b[i + 1] === 0x3c) {
      // An annotation in the list itself. It isn't a removed one: the worker has those made objects when it first uses their page.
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
  let p: ReturnType<typeof parse>
  try {
    p = parse(b)
  } catch {
    return
  }
  for (const num of p.pages()) {
    const o = p.byNum.get(num)
    const page = o && readDict(b, o.start, o.end)
    const at = page && entries(page).get('Annots')
    if (!at) continue
    let [from, to] = [page.start + at[1], page.start + at[2]]
    const own = p.byNum.get(refOf(get(page, 'Annots')))
    if (own) {
      from = b.indexOf(LIST, own.start)
      to = own.end
    }
    if (from < 0 || from >= to || b[from] !== LIST) continue
    eachRef(b, from, to, (ref, start, end) => {
      const mark = p.dictOf(ref)
      if (!mark || !get(mark, REMOVED)) return
      b.fill(SPACE, start, end)
      b.fill(SPACE, mark.start + 2, mark.end - 2)
    })
  }
}
