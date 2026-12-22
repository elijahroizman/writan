// The comments on a PDF page, as people see them: a mark (a note, a highlight, a drawing) with
// what it says, and the replies to it. In the file each reply is a note of its own that names what
// it replies to (/IRT). Here is what belongs together, and what goes when a comment is deleted.

import type { Annot } from './engine/protocol'

// PdfAnnotationSubtype and PdfAnnotationReplyType, whose module the tests can't load.
const TEXT = 1
const FREETEXT = 3
const POPUP = 16
const GROUP = 2

/** What a mark says (/Contents). A text box's is the text on the page, so it has none here. */
export const noteText = (a: Annot) => (a.type === FREETEXT || a.field || a.link ? '' : (a.raw.contents ?? '').replace(/\r\n?/g, '\n').trim())

/** A review mark other apps keep as a reply ("Accepted", "Completed"), which people don't write. */
export const isStatus = (a: Annot) => {
  const { state, stateModel } = a.raw as { state?: string; stateModel?: string }
  return !!(state || stateModel)
}

/** Part of the mark it names rather than a reply to it, as the line through replaced text is of its caret. */
const isPart = (a: Annot) => (a.raw as { replyType?: number }).replyType === GROUP

/** The mark a reply is under, however deep it is. A mark that isn't a reply is its own. */
export function rootOf(annots: Annot[], a: Annot): Annot {
  const byId = new Map(annots.map((x) => [x.id, x]))
  const seen = new Set([a])
  for (let up = byId.get(a.raw.inReplyToId ?? ''); up && !seen.has(up); up = byId.get(a.raw.inReplyToId ?? '')) seen.add((a = up))
  return a
}

/** A mark and everything under it, the mark first. */
export function threadOf(annots: Annot[], root: Annot): Annot[] {
  const replies = new Map<string, Annot[]>()
  for (const a of annots) {
    if (!a.raw.inReplyToId || a.type === POPUP) continue
    const list = replies.get(a.raw.inReplyToId)
    if (list) list.push(a)
    else replies.set(a.raw.inReplyToId, [a])
  }
  const thread = new Set([root])
  for (const a of thread) for (const reply of replies.get(a.id) ?? []) thread.add(reply)
  return [...thread]
}

/** What deleting a mark or a comment does. */
export interface Removal {
  /** The marks that go. */
  marks: Annot[]
  /** A mark that stays on the page but loses its comment. */
  clear?: Annot
  /** Replies to a comment that goes, which now reply to what it replied to. */
  moved: Annot[]
}

/** Deleting a mark takes its comment and the replies with it. */
export const markRemoval = (annots: Annot[], a: Annot): Removal => ({ marks: threadOf(annots, a), moved: [] })

/**
 * Deleting the first comment takes the replies with it. A note goes from the page too, but a
 * highlight or a drawing stays: it was there for its own sake. Deleting a reply takes only that
 * reply, with any review marks on it, and what others replied to it stays.
 */
export function noteRemoval(annots: Annot[], a: Annot): Removal {
  const root = rootOf(annots, a)
  if (a === root) {
    if (a.type === TEXT) return markRemoval(annots, a)
    const kept = new Set([a])
    const marks: Annot[] = []
    for (const x of threadOf(annots, a).slice(1)) {
      if (isPart(x) && [...kept].some((k) => k.id === x.raw.inReplyToId)) kept.add(x)
      else marks.push(x)
    }
    return { marks, clear: a, moved: [] }
  }
  const marks = [a]
  const moved: Annot[] = []
  for (const gone of marks) {
    for (const x of annots) {
      if (x.raw.inReplyToId !== gone.id || x.type === POPUP || marks.includes(x)) continue
      if (isStatus(x) || isPart(x)) marks.push(x)
      else moved.push(x)
    }
  }
  return { marks, moved }
}

const has = (a: Annot, flag: string) => !!(a.raw.flags as readonly string[] | undefined)?.includes(flag)

/** Whether the file lets a mark be moved, resized or deleted. */
export const isLoose = (a: Annot) => !has(a, 'locked') && !has(a, 'readOnly')
/** Whether what it says can be changed: the file can lock that alone, or everything else but that. */
export const isEditable = (a: Annot) => !has(a, 'lockedContents') && !has(a, 'readOnly') && !isStatus(a)
/** Whether the mark can be replied to: read-only ones aren't to be used at all. */
export const takesReplies = (a: Annot) => !has(a, 'readOnly')
export const canRemove = (r: Removal) => r.marks.every(isLoose) && r.moved.every(isLoose) && (!r.clear || isEditable(r.clear))
export const isHidden = (a: Annot) => has(a, 'hidden')

/** A date as PDF writes it, in local time with its distance from UTC. */
export function pdfDate(d: Date): string {
  const two = (n: number) => String(n).padStart(2, '0')
  const east = -d.getTimezoneOffset()
  const zone = `${east < 0 ? '-' : '+'}${two(Math.floor(Math.abs(east) / 60))}'${two(Math.abs(east) % 60)}'`
  return `D:${String(d.getFullYear()).padStart(4, '0')}${[d.getMonth() + 1, d.getDate(), d.getHours(), d.getMinutes(), d.getSeconds()].map(two).join('')}${zone}`
}

/** The time a PDF date says. Without a distance from UTC, it's taken as UTC, as the engine does. */
export function readPdfDate(s: string): Date | undefined {
  const m = /^\s*(?:D:)?(\d{4})(\d\d)?(\d\d)?(\d\d)?(\d\d)?(\d\d)?\s*(?:Z|([+-])(\d\d)'?(\d\d)?)?/.exec(s)
  if (!m) return undefined
  const [year, month, day, hour, minute, second] = [m[1], m[2] ?? 1, m[3] ?? 1, m[4] ?? 0, m[5] ?? 0, m[6] ?? 0].map(Number)
  const east = (m[7] === '-' ? -1 : 1) * (Number(m[8] ?? 0) * 60 + Number(m[9] ?? 0))
  const date = new Date(Date.UTC(year, month - 1, day, hour, minute - east, second))
  return Number.isFinite(date.getTime()) ? date : undefined
}
