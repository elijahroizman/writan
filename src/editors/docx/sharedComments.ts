// A document's comments. The engine keeps them, so that everyone who shares the document has the
// same ones on the same text (crates/office-word/src/view/comments.rs).

import type { Note, Thread } from './commentXml'

/** A comment as the engine says it (`WordDoc.comments`), the file's or one made since, which has its `note`. */
export interface EngineComment {
  id: string
  deleted: boolean
  resolved: boolean | null
  note: { root?: unknown; para?: unknown; author?: unknown; date?: unknown; text?: unknown } | null
  number: string | null
  at: [number[], number, number][] | null
  text: string | null
  lost: boolean | null
}

/** What was made and done since the document was opened, sorted out. */
export interface SharedComments {
  /** Those made since. `number` is the id each has in the saved file; `thread` the comment a reply answers. */
  notes: { id: string; number: string; thread: string | null; paraId: string; author: string; date: string; text: string }[]
  /** Ids of deleted comments, the file's and those made since. */
  deleted: string[]
  /** Whether each is resolved, for those resolved or reopened since. */
  resolved: Record<string, boolean>
  /** Where each is: `[path, start, end]` in each paragraph, in UTF-16 units; and what it says, or said before it was `lost`. */
  places: Record<string, { at: [number[], number, number][]; text: string; lost: boolean }>
}

/** Sorts out what the engine says. A note is as another copy sent it, so its words are only taken as words. */
export function sorted(comments: readonly EngineComment[]): SharedComments {
  const out: SharedComments = { notes: [], deleted: [], resolved: {}, places: {} }
  const word = (v: unknown) => (typeof v === 'string' ? v : '')
  for (const { id, deleted, resolved, note, number, at, text, lost } of comments) {
    if (resolved !== null) out.resolved[id] = resolved
    if (deleted) {
      out.deleted.push(id)
      continue
    }
    if (at) out.places[id] = { at, text: text ?? '', lost: !!lost }
    if (!note) continue
    const thread = typeof note.root === 'string' ? note.root : null
    out.notes.push({ id, number: number ?? id, thread, paraId: word(note.para), author: word(note.author), date: word(note.date), text: word(note.text) })
  }
  return out
}

/** Some of a paragraph, in UTF-16 units. */
interface Stretch {
  path: number[]
  start: number
  end: number
}

/** What to do to a comment (`comment` in the engine): a new one `at` a stretch of a paragraph (and on to the `last` one it's in), or an answer to `root`. */
export type CommentOp =
  | { do: 'add'; at: Stretch & { last?: Stretch }; author: string; date: string; text: string }
  | { do: 'add'; root: string; author: string; date: string; text: string }
  | { do: 'resolve'; id: string; on: boolean }
  | { do: 'delete'; id: string; undo?: boolean }
  | { do: 'restore'; id: string }

function compare(a: number[], b: number[]) {
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const d = (a[i] ?? -1) - (b[i] ?? -1)
    if (d) return d
  }
  return 0
}

/** The threads everyone sees, in the order of their text: the file's, as they are now, and those made since. */
export function sharedThreads(file: readonly Thread[], shared: SharedComments): { threads: Thread[]; lost: Set<string>; deleted: Set<string> } {
  const gone = new Set(shared.deleted)
  const lost = new Set<string>()
  const thread = (note: Note, replies: Note[], resolved: boolean, was?: Thread): Thread => {
    const place = shared.places[note.id]
    if (place?.lost) lost.add(note.id)
    return {
      ...note,
      replies: [...replies, ...shared.notes.filter((n) => n.thread === note.id).map(noteOf)],
      resolved: shared.resolved[note.id] ?? resolved,
      // One in a text box or a footnote is at a point: what it's on is only in the file.
      anchor: { index: 0, start: 0, text: place?.text || (was?.anchor.text ?? '') },
      at: (place?.at ?? []).map(([path, start, end]) => ({ blockId: path.join('.'), start, end })),
    }
  }
  const threads = [
    ...file.filter((t) => !gone.has(t.id)).map((t) => thread(t, t.replies.filter((r) => !gone.has(r.id)), t.resolved, t)),
    ...shared.notes.filter((n) => n.thread === null).map((n) => thread(noteOf(n), [], false)),
  ]
  const end: [number[], number] = [[Infinity], 0]
  const first = (t: Thread) => {
    const at = shared.places[t.id]?.at[0]
    return at ? ([at[0], at[1]] as [number[], number]) : end
  }
  threads.sort((a, b) => compare(first(a)[0], first(b)[0]) || first(a)[1] - first(b)[1])
  // The file's comments to take out of it. Deleting one takes its replies along.
  const deleted = file.flatMap((t) => (gone.has(t.id) ? [t.id, ...t.replies.map((r) => r.id)] : t.replies.map((r) => r.id).filter((id) => gone.has(id))))
  return { threads, lost, deleted: new Set(deleted) }
}

const noteOf = ({ id, author, date, text, paraId }: SharedComments['notes'][number]): Note => ({ id, author, date, text, paraId, })

/** `threads` with the ids they have in the file, whose text the engine has marked already. */
export function numbered(threads: readonly Thread[], shared: SharedComments): Thread[] {
  const numbers = new Map(shared.notes.map((n) => [n.id, n.number]))
  const number = <T extends Note>(n: T): T => ({ ...n, id: numbers.get(n.id) ?? n.id })
  return threads.map((t) => ({ ...number(t), replies: t.replies.map(number) }))
}
