import type { CommentEditor as Editor, HighlightRange, TextPart } from '../../engine/word/comments'
import { MessageSquarePlus } from 'lucide-react'
import type { ReactNode } from 'react'
import { useSyncExternalStore } from 'react'
import { IconButton, Section } from '../../components/ui'
import { Count } from '../blocks'
import { CommentCard, Composer, PeekCard, type PeekBox } from '../comments'
import { withKeys } from '../../state/shortcuts'
import type { Thread } from './commentXml'
import { nearest, readComments, writeComments } from './commentXml'
import type { CommentOp } from './sharedComments'
import { numbered, sharedThreads } from './sharedComments'

/** Where some text is in its paragraph after an edit: the same words, or between its first and last few characters when words inside it changed. */
function match(text: string, was: TextPart): { start: number; text: string } | null {
  if (text.startsWith(was.text, was.start)) return { start: was.start, text: was.text }
  const exact = nearest(text, was.text, was.start)
  if (exact !== -1) return { start: exact, text: was.text }
  if (was.text.length < 6) return null
  const k = Math.min(8, Math.floor(was.text.length / 2))
  const head = nearest(text, was.text.slice(0, k), was.start)
  if (head === -1) return null
  const tail = text.indexOf(was.text.slice(-k), head + 1)
  if (tail === -1 || tail + k - head > was.text.length * 2 + 40) return null
  return { start: head, text: text.slice(head, tail + k) }
}

const now = () => new Date().toISOString().replace(/\.\d+Z$/, 'Z')

/**
 * The document's comment threads, as its engine has them: it keeps them on their text, and
 * everyone who shares the document has the same ones (sharedComments.ts). What the file's own say
 * is read here, and all of it is written into the file on save.
 */
export class CommentStore {
  threads: Thread[] = []
  /** Text picked for a new comment, waiting for its words: its part of each paragraph it's in. */
  draft: TextPart[] | null = null
  active: string | null = null
  /** Threads whose text is gone; they keep their place but don't paint. */
  lost = new Set<string>()
  /** Records one undoable operation in the editor's history; set while a document editor is open. */
  recorder?: (payload: string) => void
  private version = 0
  private editVersion = 0
  private listeners = new Set<() => void>()
  private loading: Promise<void> | null = null
  private painted: { editor: Editor; key: string } | null = null
  /** The file's threads as they were read, which the engine's say what changed in. */
  private file: Thread[] = []
  /** The engine's version of the comments that's shown. */
  private shown: { editor: Editor; said: number; moved: number } | null = null

  /** Release highlight state when the document closes. */
  dispose() {
    this.painted = null
    this.ids = []
    this.listeners.clear()
  }

  subscribe = (fn: () => void) => {
    this.listeners.add(fn)
    return () => void this.listeners.delete(fn)
  }
  getVersion = () => this.version
  /** Content edits only. Text that moves and the selection don't change the saved comments. */
  getEditVersion = () => this.editVersion
  private emit() {
    this.version++
    this.listeners.forEach((fn) => fn())
  }

  /** Whether edits can move something shown here. */
  hasWork() {
    return this.threads.length > 0 || this.draft !== null
  }

  /** Whether a comment has changed since they were last shown. */
  changed(editor: Editor) {
    const version = editor.commentsVersion()
    return !!version && (this.shown?.editor !== editor || version[0] !== this.shown.said)
  }

  /** Shows the comments as the engine has them. */
  private show(editor: Editor) {
    const version = editor.commentsVersion()
    if (!version || (this.shown?.editor === editor && this.shown.moved === version[1])) return
    const shared = editor.comments()
    if (!shared) return
    const said = this.shown?.said !== version[0]
    if (this.shown && said) this.editVersion++
    this.shown = { editor, said: version[0], moved: version[1] }
    const { threads, lost } = sharedThreads(this.file, shared)
    // Where they are is on the page. The panel only has what they're on.
    const same = !said && threads.every((t, i) => t.id === this.threads[i].id && t.anchor.text === this.threads[i].anchor.text && lost.has(t.id) === this.lost.has(t.id))
    this.threads = threads
    this.lost = lost
    if (this.active && !threads.some((t) => t.id === this.active)) this.active = null
    this.paint(editor)
    if (!same) this.emit()
  }

  /** Does something to a comment, and records how to undo it. */
  private run(editor: Editor | null, op: CommentOp, undo: (id: string) => CommentOp, redo: (id: string) => CommentOp) {
    const id = editor?.comment(op) ?? null
    if (!editor || id === null) return
    if (op.do === 'add' && 'at' in op) this.active = id
    this.recorder?.(JSON.stringify({ undo: undo(id), redo: redo(id) }))
    this.show(editor)
    this.paint(editor)
    this.emit()
  }

  /** Read the threads of a document that was just opened. */
  load(editor: Editor, original: Uint8Array | null) {
    this.threads = []
    this.draft = null
    this.lost.clear()
    this.painted = null
    this.file = []
    this.shown = null
    this.loading = null
    if (editor.hasComments()) {
      editor.keepComments()
      if (original) {
        this.loading = readComments(original)
          .then((file) => {
            this.file = file
            this.shown = null
            this.show(editor)
          })
          .catch((error) => console.error('Could not read comments', error))
      }
    }
    this.emit()
  }

  /** Follow the text after an edit, and repaint when any highlight moved. */
  relocate(editor: Editor) {
    this.show(editor)
    if (!this.draft) return
    const paragraphs = new Map(editor.paragraphs().map((p) => [p.paraId, p]))
    const draft = this.draft.flatMap((part) => {
      const p = paragraphs.get(part.paraId)
      const at = p && match(p.text, part)
      return at ? [{ ...part, ...at, blockId: p.blockId }] : []
    })
    const same = draft.length === this.draft.length && draft.every((part, i) => part.text === this.draft![i].text)
    this.draft = draft.length ? draft : null
    this.paint(editor)
    if (!same) this.emit()
  }

  paint(editor: Editor) {
    const ranges: HighlightRange[] = []
    const ids: string[] = []
    const add = (id: string, parts: readonly { blockId: string; start: number; end: number }[]) => {
      const shown = parts.filter((p) => p.end > p.start)
      if (shown.length) for (const p of shown) ranges.push({ index: ids.length, ...p })
      if (shown.length) ids.push(id)
    }
    for (const t of this.threads) if (!t.resolved && !this.lost.has(t.id)) add(t.id, t.at ?? [])
    if (this.draft) add('draft', this.draft.map(({ blockId, start, text }) => ({ blockId, start, end: start + text.length })))
    this.ids = ids
    const activeIndex = ids.indexOf(this.draft ? 'draft' : (this.active ?? ''))
    const key = JSON.stringify([activeIndex, ranges])
    if (this.painted?.editor === editor ? this.painted.key === key : !ranges.length) return
    try {
      editor.setHighlights('comments', ranges, { color: 'rgba(255, 196, 0, 0.3)', activeColor: 'rgba(255, 166, 0, 0.55)', activeIndex })
      this.painted = { editor, key }
    } catch (error) {
      this.painted = null
      console.error('Could not highlight comments', error)
    }
  }
  /** The painted threads' ids, by their ranges' `index` ('draft' for a comment being written). */
  private ids: string[] = []

  /** The thread whose highlighted text is under a point in the document. */
  threadAt(editor: Editor, x: number, y: number) {
    return this.hitAt(editor, x, y)?.id ?? null
  }

  /** The thread under a point, and the highlighted line box there. */
  hitAt(editor: Editor, x: number, y: number) {
    const hit = editor.getHighlightsAt(x, y).find((h) => h.name === 'comments')
    const id = hit ? this.ids[hit.index] : null
    return hit && id && id !== 'draft' ? { id, rect: hit.rect } : null
  }

  /** Start a comment on the selected text. Answers false when nothing is selected. */
  begin(editor: Editor) {
    if (!editor.mayComment()) return false
    const draft = editor.selected()
    if (!draft.some((part) => part.text.trim())) return false
    this.draft = draft
    this.active = null
    this.paint(editor)
    this.emit()
    return true
  }

  cancel(editor: Editor | null) {
    this.draft = null
    if (editor) this.paint(editor)
    this.emit()
  }

  post(editor: Editor | null, text: string, author: string) {
    if (!editor || !text.trim()) return
    this.relocate(editor)
    if (!this.draft) return
    const parts = this.draft.map(({ blockId, start, text }) => ({ path: blockId.split('.').map(Number), start, end: start + text.length }))
    const last = parts.length > 1 ? parts[parts.length - 1] : undefined
    this.draft = null
    this.add(editor, { at: { ...parts[0], last } }, text, author)
  }

  reply(editor: Editor | null, id: string, text: string, author: string) {
    if (text.trim()) this.add(editor, { root: id }, text, author)
  }

  private add(editor: Editor | null, on: Pick<Extract<CommentOp, { at: unknown }>, 'at'> | { root: string }, text: string, author: string) {
    this.run(
      editor,
      { do: 'add', ...on, author, date: now(), text: text.trim() },
      (id) => ({ do: 'delete', id, undo: true }),
      (id) => ({ do: 'restore', id }),
    )
  }

  resolve(editor: Editor | null, id: string, resolved: boolean) {
    if (!this.threads.some((t) => t.id === id && t.resolved !== resolved)) return
    const op = (on: boolean): CommentOp => ({ do: 'resolve', id, on })
    this.run(editor, op(resolved), () => op(!resolved), () => op(resolved))
  }

  remove(editor: Editor | null, id: string, replyId?: string) {
    const op: CommentOp = { do: 'delete', id: replyId ?? id }
    this.run(editor, op, (id) => ({ do: 'restore', id }), () => op)
  }

  /** Applies undo/redo payloads the engine handed back. */
  applyExternal(payloads: readonly string[], direction: 'undo' | 'redo', editor: Editor | null) {
    if (!editor) return
    for (const raw of payloads) editor.comment((JSON.parse(raw) as { undo: CommentOp; redo: CommentOp })[direction])
    this.show(editor)
  }

  /** Make a thread the current one, and show and select its text. */
  focus(editor: Editor | null, id: string | null, reveal = false) {
    this.active = id
    if (editor) {
      this.paint(editor)
      const t = this.threads.find((x) => x.id === id)
      if (reveal && t?.at?.length) {
        const from = { blockId: t.at[0].blockId, offset: t.at[0].start }
        const last = t.at[t.at.length - 1]
        editor.select(from, t.resolved ? from : { blockId: last.blockId, offset: last.end })
      }
    }
    this.emit()
  }

  /** The saved document with the threads written in: as they were with `bytes`, whatever is edited while it's written. */
  async write(editor: Editor, bytes: Uint8Array) {
    const shared = editor.comments()
    if (!shared || (!shared.notes.length && !shared.deleted.length && !Object.keys(shared.resolved).length)) return bytes
    await this.loading
    const { threads, deleted } = sharedThreads(this.file, shared)
    return writeComments(bytes, numbered(threads, shared), deleted)
  }
}

export function useComments(store: CommentStore) {
  useSyncExternalStore(store.subscribe, store.getVersion)
  return store
}

function ThreadCard({ store, editor, thread, canComment }: { store: CommentStore; editor: Editor | null; thread: Thread; canComment: boolean }) {
  return (
    <CommentCard
      thread={thread}
      active={store.active === thread.id}
      quote={thread.anchor.text}
      lost={store.lost.has(thread.id)}
      onPick={() => store.focus(editor, thread.id, true)}
      {...(canComment
        ? {
            onResolve: (on: boolean) => store.resolve(editor, thread.id, on),
            onRemove: (replyId?: string) => store.remove(editor, thread.id, replyId),
            onReply: (text: string, author: string) => store.reply(editor, thread.id, text, author),
          }
        : {})}
    />
  )
}

/** A thread shown over its text while the pointer rests on it; `at` is the highlighted line box. */
export function CommentPeek({ store, id, at }: { store: CommentStore; id: string; at: PeekBox }) {
  useComments(store)
  const thread = store.threads.find((t) => t.id === id)
  return thread ? <PeekCard thread={thread} at={at} /> : null
}

/** The inspector's Comments section: add one on the selected text, and every thread in the document. */
export function CommentsSection({ store, editor, canAdd, canComment, children }: { store: CommentStore; editor: Editor | null; canAdd: boolean; /** Not in a document that's only for reading, or to fill in. */ canComment: boolean; children?: ReactNode }) {
  useComments(store)
  const open = store.threads.filter((t) => !t.resolved).length
  return (
    <Section
      title="Comments"
      actions={
        <span className="block-head-end">
        <Count n={open} />
        <IconButton
          label={withKeys('Add comment', 'docx.comment')}
          size="sm"
          disabled={!canAdd || !canComment || !editor}
          onMouseDown={(e) => e.preventDefault() /* keep the selection */}
          onClick={() => editor && store.begin(editor)}
        >
          <MessageSquarePlus size={14} />
        </IconButton>
        </span>
      }
    >
      {store.draft && (
        <div className="comment active">
          <div className="comment-quote">{store.draft.map((part) => part.text.replaceAll('\uFFFC', '')).join('\n')}</div>
          <Composer
            autoFocus
            placeholder="Add a comment"
            submitLabel="Comment"
            onSubmit={(text, author) => {
              store.post(editor, text, author)
              editor?.focus()
            }}
            onCancel={() => {
              store.cancel(editor)
              editor?.focus()
            }}
          />
        </div>
      )}
      {store.threads.map((t) => (
        <ThreadCard key={t.id} store={store} editor={editor} thread={t} canComment={canComment} />
      ))}
      {children}
    </Section>
  )
}
