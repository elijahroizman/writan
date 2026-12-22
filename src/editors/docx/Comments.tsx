import type { CommentEditor as Editor, HighlightRange } from '../../engine/word/comments'
import { Check, MessageSquarePlus, RotateCcw, Trash2 } from 'lucide-react'
import type { ReactNode } from 'react'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Button, IconButton, Section } from '../../components/ui'
import { Count } from '../blocks'
import { askName } from '../../state/name'
import { withKeys } from '../../state/shortcuts'
import type { Anchor, Note, Thread } from './commentXml'
import { initialsOf, nearest, newParaId, readComments, writeComments } from './commentXml'
import type { CommentOp } from './sharedComments'
import { numbered, sharedThreads } from './sharedComments'

type Paragraphs = readonly { paraId?: string; blockId?: string; text: string }[]

const MAX_CACHED_PARAGRAPHS = 50_000

function buildIndexOf(paragraphs: Paragraphs) {
  const indexOf = new Map<string | undefined, number>()
  let uniqueParaIds = true
  for (let i = 0; i < paragraphs.length; i++) {
    const id = paragraphs[i].paraId
    if (!id || indexOf.has(id)) uniqueParaIds = false
    indexOf.set(id, i)
  }
  return { indexOf, uniqueParaIds }
}

/** Search `[from, to)` for exact `text` in outward distance order from `originIndex`, skipping `skipIndex`. */
function searchRangeOutward(
  text: string,
  paragraphs: Paragraphs,
  originIndex: number,
  skipIndex: number | undefined,
  from: number,
  to: number,
): (Anchor & { found: boolean }) | null {
  if (text.length < 3 || from >= to) return null
  if (originIndex < from) {
    for (let j = from; j < to; j++) {
      if (j === skipIndex) continue
      const p = paragraphs[j]
      const start = p.text.indexOf(text)
      if (start !== -1) return { paraId: p.paraId ?? '', index: j, start, text, found: true }
    }
    return null
  }
  if (originIndex >= to) {
    for (let j = to - 1; j >= from; j--) {
      if (j === skipIndex) continue
      const p = paragraphs[j]
      const start = p.text.indexOf(text)
      if (start !== -1) return { paraId: p.paraId ?? '', index: j, start, text, found: true }
    }
    return null
  }
  if (originIndex !== skipIndex) {
    const p = paragraphs[originIndex]
    const start = p.text.indexOf(text)
    if (start !== -1) return { paraId: p.paraId ?? '', index: originIndex, start, text, found: true }
  }
  const maxD = Math.max(originIndex - from, to - 1 - originIndex)
  for (let d = 1; d <= maxD; d++) {
    const left = originIndex - d
    if (left >= from && left !== skipIndex) {
      const p = paragraphs[left]
      const start = p.text.indexOf(text)
      if (start !== -1) return { paraId: p.paraId ?? '', index: left, start, text, found: true }
    }
    const right = originIndex + d
    if (right < to && right !== skipIndex) {
      const p = paragraphs[right]
      const start = p.text.indexOf(text)
      if (start !== -1) return { paraId: p.paraId ?? '', index: right, start, text, found: true }
    }
  }
  return null
}

/** Find an anchor's text again after edits: where it was, or nearby when the paragraph changed. */
function locate(a: Anchor, paragraphs: Paragraphs, indexOf: Map<string | undefined, number>): (Anchor & { found: boolean }) | null {
  // A paragraph that had no Word id when the comment was made has one once the document is saved
  // (or its history looked at): it's still where it was.
  const i = indexOf.get(a.paraId) ?? (a.paraId.startsWith('#') && a.index < paragraphs.length ? a.index : undefined)
  if (i !== undefined) {
    const at = match(paragraphs[i].text, a)
    if (at) return { ...a, ...at, index: i, found: true }
    if (!a.text) return { ...a, index: i, found: true }
  }
  // Enter split the paragraph, or the text was cut and pasted: look outward from where it was.
  const nearby = searchRangeOutward(a.text, paragraphs, a.index, i, 0, paragraphs.length)
  if (nearby) return nearby
  return i === undefined ? null : { ...a, index: i, start: Math.min(a.start, paragraphs[i].text.length), found: false }
}

/** The anchor's text in a paragraph: exact, or between its first and last few characters when words inside it changed. */
function match(text: string, a: Anchor): { start: number; text: string } | null {
  if (a.text && a.start >= 0 && text.startsWith(a.text, a.start)) return { start: a.start, text: a.text }
  const exact = nearest(text, a.text, a.start)
  if (exact !== -1) return { start: exact, text: a.text }
  if (a.text.length < 6) return null
  const k = Math.min(8, Math.floor(a.text.length / 2))
  const head = nearest(text, a.text.slice(0, k), a.start)
  if (head === -1) return null
  const tail = text.indexOf(a.text.slice(-k), head + 1)
  if (tail === -1 || tail + k - head > a.text.length * 2 + 40) return null
  return { start: head, text: text.slice(head, tail + k) }
}

interface PaintedRange {
  id: string
  blockId: string
  start: number
  length: number
}

interface PaintedState {
  editor: Editor
  activeIndex: number
  ranges: PaintedRange[]
}

interface RelocateSnapshot {
  editor: Editor
  paragraphs: Paragraphs
  uniqueParaIds: boolean
  indexOf: Map<string | undefined, number> | null
}

type UndoOp =
  | { kind: 'post'; thread: Thread; index: number }
  | { kind: 'reply'; threadId: string; reply: Note; index: number }
  | { kind: 'removeThread'; thread: Thread; index: number; deleted: string[] }
  | { kind: 'removeReply'; threadId: string; reply: Note; index: number; deleted: string[] }
  | { kind: 'resolve'; id: string; resolved: boolean }
  /** Made while shared: what to have the engine do. */
  | { kind: 'shared'; undo: CommentOp; redo: CommentOp }

const now = () => new Date().toISOString().replace(/\.\d+Z$/, 'Z')

const keyOf = (threads: readonly Thread[], deleted: ReadonlySet<string>) => JSON.stringify({ threads, deleted: [...deleted].sort() })

/**
 * The document's comment threads, kept beside the engine (whose comment commands need its paid
 * review module). Threads follow their text as it moves, paint as highlights, and are written
 * into the file on save. Once the document is shared the engine keeps them instead, so that
 * everyone has the same ones, and this shows what it says (sharedComments.ts).
 */
export class CommentStore {
  threads: Thread[] = []
  /** Ids of comments from the file that were deleted. */
  deleted = new Set<string>()
  /** Text picked for a new comment, waiting for its words. */
  draft: Anchor | null = null
  active: string | null = null
  /** Threads whose text can no longer be found; they keep their place but don't paint. */
  lost = new Set<string>()
  /** Whether a comment mutation requires package serialization on every later save. */
  private touched = false
  /** Records one undoable operation in the editor's history; set while a document editor is open. */
  recorder?: (payload: string) => void
  /** Serialized comments as they were when opened or last saved. */
  private saved = keyOf([], new Set())
  private version = 0
  private editVersion = 0
  private listeners = new Set<() => void>()
  private loading: Promise<void> | null = null
  private loaded = true
  private snapshot: RelocateSnapshot | null = null
  private lastPainted: PaintedState | null = null
  private highlightsActive = false
  private anchorsDirty = true
  /** The file's threads as they were read, which the engine's say what changed in. */
  private file: Thread[] = []
  /** The engine's version of the comments that's shown, once it keeps them. */
  private shown: { editor: Editor; said: number; moved: number } | null = null

  constructor(private onEdit: (dirty: boolean) => void) {}

  /** Release cached paragraph snapshots and highlight state when the document closes. */
  dispose() {
    this.snapshot = null
    this.lastPainted = null
    this.highlightsActive = false
    this.anchorsDirty = true
    this.ids = []
    this.listeners.clear()
  }

  /** Whether edits need to schedule comment anchor relocation. */
  hasWork() {
    return this.threads.length > 0 || this.draft !== null || this.highlightsActive
  }

  private saveSnapshot(editor: Editor, paragraphs: Paragraphs, uniqueParaIds: boolean, indexOf: Map<string | undefined, number> | null) {
    if (paragraphs.length > MAX_CACHED_PARAGRAPHS) {
      this.snapshot = null
      return
    }
    this.snapshot = { editor, paragraphs, uniqueParaIds, indexOf }
  }

  private samePainted(editor: Editor, activeIndex: number, ranges: readonly PaintedRange[]) {
    const prev = this.lastPainted
    if (!prev || prev.editor !== editor || prev.activeIndex !== activeIndex || prev.ranges.length !== ranges.length) return false
    for (let i = 0; i < ranges.length; i++) {
      const a = prev.ranges[i]
      const b = ranges[i]
      if (a.id !== b.id || a.blockId !== b.blockId || a.start !== b.start || a.length !== b.length) return false
    }
    return true
  }

  subscribe = (fn: () => void) => {
    this.listeners.add(fn)
    return () => void this.listeners.delete(fn)
  }
  getVersion = () => this.version
  /** Content edits only. Highlight relocation and selection do not change the saved comments. */
  getEditVersion = () => this.editVersion
  private emit() {
    this.version++
    this.listeners.forEach((fn) => fn())
  }
  isDirty() {
    return keyOf(this.threads, this.deleted) !== this.saved
  }

  markSaved() {
    this.saved = keyOf(this.threads, this.deleted)
  }

  /** Whether the engine keeps the comments and one has changed since they were last shown. */
  sharedChanged(editor: Editor) {
    const version = editor.sharedVersion()
    return !!version && (this.shown?.editor !== editor || version[0] !== this.shown.said)
  }

  /** Shows the comments as the engine has them. Answers false while this keeps them. */
  private showShared(editor: Editor) {
    const version = editor.sharedVersion()
    const shared = version && (this.shown?.editor !== editor || this.shown.moved !== version[1]) ? editor.shared() : null
    if (!version || !shared) return !!version
    if (this.shown && this.shown.said !== version[0]) this.editVersion++
    this.shown = { editor, said: version[0], moved: version[1] }
    const { threads, lost, deleted } = sharedThreads(this.file, shared)
    this.threads = threads
    this.lost = lost
    this.deleted = deleted
    if (this.active && !threads.some((t) => t.id === this.active)) this.active = null
    this.paint(editor)
    this.emit()
    return true
  }

  /** Does something to a comment the engine keeps, and records how to undo it. */
  private share(editor: Editor, op: CommentOp, undo: (id: string) => CommentOp, redo: (id: string) => CommentOp) {
    const id = editor.comment(op)
    if (id === null) return
    if (op.do === 'add' && 'at' in op) this.active = id
    this.record({ kind: 'shared', undo: undo(id), redo: redo(id) })
    this.showShared(editor)
  }

  private record(op: UndoOp) {
    this.recorder?.(JSON.stringify(op))
  }

  private edited(editor: Editor | null) {
    this.touched = true
    this.editVersion++
    this.onEdit(this.isDirty())
    if (editor) this.paint(editor)
    this.emit()
  }

  /** Read the threads of a document that was just opened. */
  load(editor: Editor, original: Uint8Array | null) {
    this.threads = []
    this.deleted.clear()
    this.draft = null
    this.lost.clear()
    this.saved = keyOf([], new Set())
    this.touched = false
    this.snapshot = null
    this.lastPainted = null
    this.highlightsActive = false
    this.anchorsDirty = true
    this.loaded = false
    this.file = []
    this.shown = null
    this.loading = (async () => {
      if (!original || !editor.hasComments()) return
      // Read from original when paragraph ids already exist; fall back to the engine's save so
      // older files without w14:paraId get matching synthetic ids.
      const paragraphs = editor.query({ type: 'paragraphs' })
      const missingIds = paragraphs.some((p) => !p.paraId || p.paraId.startsWith('#'))
      const bytes = missingIds ? new Uint8Array(await editor.save()) : original
      const loaded = await readComments(bytes)
      this.file = structuredClone(loaded)
      if (editor.sharedVersion()) {
        this.shown = null
        this.showShared(editor)
        return
      }
      this.saved = keyOf(loaded, new Set())
      // Keep anything posted while the file's comments were still being read.
      this.threads = [...loaded, ...this.threads].sort((a, b) => a.anchor.index - b.anchor.index || a.anchor.start - b.anchor.start)
      this.anchorsDirty = true
      this.relocate(editor)
    })()
      .catch((error) => console.error('Could not read comments', error))
      .finally(() => (this.loaded = true))
    this.emit()
  }

  /** Follow every thread's text after an edit, and repaint when any highlight moved. */
  relocate(editor: Editor) {
    if (this.showShared(editor)) {
      if (!this.draft) return
      const paragraphs = editor.query({ type: 'paragraphs' })
      const next = locate(this.draft, paragraphs, buildIndexOf(paragraphs).indexOf)
      this.draft = next?.found ? { paraId: next.paraId, index: next.index, start: next.start, text: next.text } : null
      this.paint(editor, paragraphs)
      this.emit()
      return
    }
    if (!this.threads.length && !this.draft) {
      this.ids = []
      this.snapshot = null
      this.anchorsDirty = false
      if (this.highlightsActive) {
        this.highlightsActive = false
        this.lastPainted = null
        try {
          editor.clearHighlights('comments')
        } catch {
          // Ignore errors if the editor was disposed before cleanup ran.
        }
      }
      return
    }
    let paragraphs: Paragraphs
    try {
      paragraphs = editor.query({ type: 'paragraphs' })
    } catch {
      return
    }
    if (!this.anchorsDirty && this.snapshot && this.snapshot.editor === editor && this.snapshot.paragraphs === paragraphs) {
      if (this.lastPainted?.editor !== editor) this.paint(editor, paragraphs)
      return
    }

    const prev = !this.anchorsDirty && this.snapshot && this.snapshot.editor === editor ? this.snapshot : null
    if (prev) {
      const prevParas = prev.paragraphs
      const n = prevParas.length
      const m = paragraphs.length
      const delta = m - n
      const minLen = Math.min(n, m)

      let pre = 0
      while (
        pre < minLen &&
        paragraphs[pre].paraId === prevParas[pre].paraId &&
        paragraphs[pre].blockId === prevParas[pre].blockId &&
        paragraphs[pre].text === prevParas[pre].text
      ) {
        pre++
      }
      if (pre === n && pre === m) {
        this.saveSnapshot(editor, paragraphs, prev.uniqueParaIds, prev.indexOf)
        if (this.lastPainted?.editor !== editor) this.paint(editor, paragraphs)
        return
      }

      let suf = 0
      const maxSuf = minLen - pre
      while (
        suf < maxSuf &&
        paragraphs[m - 1 - suf].paraId === prevParas[n - 1 - suf].paraId &&
        paragraphs[m - 1 - suf].text === prevParas[n - 1 - suf].text
      ) {
        suf++
      }
      const midEnd = m - suf
      const oldMidEnd = n - suf

      let sameParaIds = delta === 0
      if (sameParaIds) {
        for (let j = pre; j < midEnd; j++) {
          if (paragraphs[j].paraId !== prevParas[j].paraId) {
            sameParaIds = false
            break
          }
        }
      }

      let uniqueParaIds = false
      let lazyIndexOf: Map<string | undefined, number> | null = null
      if (sameParaIds) {
        uniqueParaIds = prev.uniqueParaIds
        lazyIndexOf = prev.indexOf
      } else if (prev.uniqueParaIds && prev.indexOf) {
        uniqueParaIds = true
        const seenMid = midEnd - pre > 1 ? new Set<string>() : null
        for (let j = pre; j < midEnd; j++) {
          const id = paragraphs[j].paraId
          if (!id) {
            uniqueParaIds = false
            break
          }
          const oldPos = prev.indexOf.get(id)
          if (oldPos !== undefined && (oldPos < pre || oldPos >= oldMidEnd)) {
            uniqueParaIds = false
            break
          }
          if (seenMid) {
            if (seenMid.has(id)) {
              uniqueParaIds = false
              break
            }
            seenMid.add(id)
          }
        }
      } else {
        const built = buildIndexOf(paragraphs)
        uniqueParaIds = built.uniqueParaIds
        lazyIndexOf = built.indexOf
      }

      if (uniqueParaIds) {
        const getIndexOf = () => {
          if (!lazyIndexOf) lazyIndexOf = buildIndexOf(paragraphs).indexOf
          return lazyIndexOf
        }
        let midParaIdSet: Set<string> | null = null
        const midHasParaId = (id: string) => {
          if (pre >= midEnd) return false
          if (midEnd - pre <= 4) {
            for (let j = pre; j < midEnd; j++) if (paragraphs[j].paraId === id) return true
            return false
          }
          if (!midParaIdSet) {
            midParaIdSet = new Set()
            for (let j = pre; j < midEnd; j++) {
              const pid = paragraphs[j].paraId
              if (pid) midParaIdSet.add(pid)
            }
          }
          return midParaIdSet.has(id)
        }

        let paintChanged = false
        let uiChanged = false

        for (const t of this.threads) {
          const a = t.anchor
          const wasLost = this.lost.has(t.id)
          if (!wasLost) {
            if (a.paraId && a.index < pre && paragraphs[a.index]?.paraId === a.paraId) continue
            if (a.paraId && a.index >= oldMidEnd && paragraphs[a.index + delta]?.paraId === a.paraId) {
              const newIndex = a.index + delta
              if (delta !== 0) t.anchor = { paraId: a.paraId, index: newIndex, start: a.start, text: a.text }
              if (!t.resolved && (delta !== 0 || paragraphs[newIndex].blockId !== prevParas[a.index].blockId)) paintChanged = true
              continue
            }
            const next = locate(a, paragraphs, getIndexOf())
            const nowLost = !next?.found
            if (nowLost) this.lost.add(t.id)
            else this.lost.delete(t.id)
            if (next) {
              if (next.text !== a.text || nowLost !== wasLost) uiChanged = true
              if (
                !t.resolved &&
                (nowLost !== wasLost ||
                  next.start !== a.start ||
                  next.text.length !== a.text.length ||
                  next.index !== a.index ||
                  paragraphs[next.index]?.blockId !== prevParas[a.index]?.blockId)
              ) {
                paintChanged = true
              }
              t.anchor = { paraId: next.paraId, index: next.index, start: next.start, text: next.text }
            } else {
              uiChanged = true
              if (!t.resolved) paintChanged = true
            }
          } else if (a.paraId && a.index < pre && paragraphs[a.index]?.paraId === a.paraId) {
            const recovered = searchRangeOutward(a.text, paragraphs, a.index, a.index, pre, midEnd)
            if (recovered) {
              this.lost.delete(t.id)
              t.anchor = { paraId: recovered.paraId, index: recovered.index, start: recovered.start, text: recovered.text }
              uiChanged = true
              if (!t.resolved) paintChanged = true
            }
          } else if (a.paraId && a.index >= oldMidEnd && paragraphs[a.index + delta]?.paraId === a.paraId) {
            const newIndex = a.index + delta
            const recovered = searchRangeOutward(a.text, paragraphs, a.index, newIndex, pre, midEnd)
            if (recovered) {
              this.lost.delete(t.id)
              t.anchor = { paraId: recovered.paraId, index: recovered.index, start: recovered.start, text: recovered.text }
              uiChanged = true
              if (!t.resolved) paintChanged = true
            } else if (delta !== 0) {
              t.anchor = { paraId: a.paraId, index: newIndex, start: a.start, text: a.text }
            }
          } else if (!a.paraId || (!a.paraId.startsWith('#') && !midHasParaId(a.paraId))) {
            const recovered = searchRangeOutward(a.text, paragraphs, a.index, undefined, pre, midEnd)
            if (recovered) {
              this.lost.delete(t.id)
              t.anchor = { paraId: recovered.paraId, index: recovered.index, start: recovered.start, text: recovered.text }
              uiChanged = true
              if (!t.resolved) paintChanged = true
            }
          } else {
            const next = locate(a, paragraphs, getIndexOf())
            const nowLost = !next?.found
            if (nowLost) this.lost.add(t.id)
            else this.lost.delete(t.id)
            if (next) {
              if (next.text !== a.text || nowLost !== wasLost) uiChanged = true
              if (!t.resolved && nowLost !== wasLost) paintChanged = true
              t.anchor = { paraId: next.paraId, index: next.index, start: next.start, text: next.text }
            }
          }
        }

        if (this.draft) {
          const d = this.draft
          if (d.paraId && d.index < pre && paragraphs[d.index]?.paraId === d.paraId) {
            // Draft is in the unchanged prefix.
          } else if (d.paraId && d.index >= oldMidEnd && paragraphs[d.index + delta]?.paraId === d.paraId) {
            const newIndex = d.index + delta
            if (delta !== 0) {
              this.draft = { paraId: d.paraId, index: newIndex, start: d.start, text: d.text }
              paintChanged = true
            } else if (paragraphs[newIndex].blockId !== prevParas[d.index].blockId) {
              paintChanged = true
            }
          } else {
            const next = locate(d, paragraphs, getIndexOf())
            const nextDraft = next?.found ? { paraId: next.paraId, index: next.index, start: next.start, text: next.text } : null
            if (!nextDraft) {
              this.draft = null
              paintChanged = true
              uiChanged = true
            } else {
              if (nextDraft.text !== d.text) uiChanged = true
              if (
                nextDraft.index !== d.index ||
                nextDraft.start !== d.start ||
                nextDraft.text.length !== d.text.length ||
                paragraphs[nextDraft.index]?.blockId !== prevParas[d.index]?.blockId
              ) {
                paintChanged = true
              }
              this.draft = nextDraft
            }
          }
        }

        this.saveSnapshot(editor, paragraphs, true, lazyIndexOf)
        if (paintChanged || this.lastPainted?.editor !== editor) this.paint(editor, paragraphs)
        if (uiChanged) this.emit()
        return
      }
    }

    const { indexOf, uniqueParaIds } = buildIndexOf(paragraphs)
    this.lost.clear()
    for (const t of this.threads) {
      const next = locate(t.anchor, paragraphs, indexOf)
      if (!next?.found) this.lost.add(t.id)
      if (next) t.anchor = { paraId: next.paraId, index: next.index, start: next.start, text: next.text }
    }
    if (this.draft) {
      const next = locate(this.draft, paragraphs, indexOf)
      this.draft = next?.found ? { paraId: next.paraId, index: next.index, start: next.start, text: next.text } : null
    }
    this.anchorsDirty = false
    this.saveSnapshot(editor, paragraphs, uniqueParaIds, indexOf)
    this.paint(editor, paragraphs)
    this.emit()
  }

  /** The engine's address for an anchor's text, for highlighting and selecting it. */
  private matchFor(editor: Editor, a: Anchor) {
    if (!a.text.trim()) return null
    try {
      return editor.findMatches(a.text.slice(0, 200), { matchCase: true }).find((m) => m.paragraphIndex === a.index && m.start === a.start) ?? null
    } catch {
      return null
    }
  }

  paint(editor: Editor, cachedParagraphs?: Paragraphs) {
    const ranges: HighlightRange[] = []
    const nextIds: string[] = []
    const nextPainted: PaintedRange[] = []
    let paragraphs = cachedParagraphs
    const add = (id: string, a: Anchor) => {
      if (!a.text.trim()) return
      if (!paragraphs) {
        try {
          paragraphs = editor.query({ type: 'paragraphs' })
        } catch {
          paragraphs = []
        }
      }
      const p = paragraphs[a.index]
      const blockId = p?.blockId ?? this.matchFor(editor, a)?.blockId
      if (!blockId) return
      nextIds.push(id)
      ranges.push({ blockId, start: a.start, length: a.text.length, expectedText: a.text })
      nextPainted.push({ id, blockId, start: a.start, length: a.text.length })
    }
    for (const t of this.threads) {
      if (t.resolved || this.lost.has(t.id)) continue
      if (!t.at) add(t.id, t.anchor)
      for (const { blockId, start, end } of t.at ?? []) {
        if (start === end) continue
        nextIds.push(t.id)
        ranges.push({ blockId, start, length: end - start })
        nextPainted.push({ id: t.id, blockId, start, length: end - start })
      }
    }
    if (this.draft) add('draft', this.draft)
    this.ids = nextIds
    const activeIndex = this.ids.indexOf(this.draft ? 'draft' : (this.active ?? ''))
    if (this.samePainted(editor, activeIndex, nextPainted)) return
    try {
      editor.setHighlights('comments', ranges, {
        color: 'rgba(255, 196, 0, 0.3)',
        activeColor: 'rgba(255, 166, 0, 0.55)',
        activeIndex,
        className: 'ws-comment-mark',
        priority: -10,
      })
      this.highlightsActive = ranges.length > 0
      this.lastPainted = nextPainted.length <= MAX_CACHED_PARAGRAPHS ? { editor, activeIndex, ranges: nextPainted } : null
    } catch (error) {
      this.lastPainted = null
      console.error('Could not highlight comments', error)
    }
  }
  /** Thread ids in the order of the painted ranges ('draft' for a comment being written). */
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
    const selection = editor.query({ type: 'selection' })
    const selected = editor.query({ type: 'selectedText' })
    if (!selection || !selected.trim() || !('paraId' in selection.from)) return false
    const paragraphs = editor.query({ type: 'paragraphs' })
    const index = paragraphs.findIndex((p) => p.paraId === (selection.from as { paraId: string }).paraId)
    if (index === -1) return false
    const paragraph = paragraphs[index].text
    // Across paragraphs, the comment covers the part of the first one.
    const multi = 'paraId' in selection.to && selection.to.paraId !== selection.from.paraId
    const text = multi ? selected.split(/\r?\n/)[0] : selected
    let starts: number[] = []
    for (let i = paragraph.indexOf(text); i !== -1; i = paragraph.indexOf(text, i + 1)) starts.push(i)
    if (multi) starts = starts.filter((s) => s + text.length === paragraph.length)
    if (!starts.length) return false
    const start = starts.length === 1 ? starts[0] : this.pickOccurrence(editor, { paraId: '', index, start: 0, text }, starts)
    this.draft = { paraId: paragraphs[index].paraId ?? '', index, start, text }
    this.active = null
    this.anchorsDirty = true
    this.paint(editor)
    this.emit()
    return true
  }

  /** Which of several copies of the selected words is the selected one: the one under the selection's first line. */
  private pickOccurrence(editor: Editor, base: Anchor, starts: number[]) {
    const rect = editor.selectionRect()
    const ranges = starts.flatMap((start) => {
      const m = this.matchFor(editor, { ...base, start })
      return m ? [{ blockId: m.blockId, start, length: base.text.length }] : []
    })
    if (!rect || ranges.length !== starts.length) return starts[0]
    try {
      editor.setHighlights('comment-probe', ranges, { color: 'transparent' })
      const hit = editor.getHighlightsAt(rect.left + Math.min(4, rect.width / 2), rect.top + rect.height / 2).find((h) => h.name === 'comment-probe')
      return hit ? starts[hit.index] : starts[0]
    } finally {
      editor.clearHighlights('comment-probe')
    }
  }

  cancel(editor: Editor | null) {
    this.draft = null
    this.anchorsDirty = true
    if (editor) this.paint(editor)
    this.emit()
  }

  private nextId() {
    let max = -1
    for (const t of this.threads) for (const n of [t, ...t.replies]) max = Math.max(max, Number(n.id) || 0)
    for (const id of this.deleted) max = Math.max(max, Number(id) || 0)
    return String(max + 1)
  }

  private note(text: string, author: string): Note {
    const taken = new Set(this.threads.flatMap((t) => [t.paraId, ...t.replies.map((r) => r.paraId)]))
    return { id: this.nextId(), author, date: now(), text, paraId: newParaId(taken), inFile: false }
  }

  post(editor: Editor | null, text: string, author: string) {
    if (editor?.sharedVersion()) this.relocate(editor)
    if (!this.draft || !text.trim()) return
    if (editor?.sharedVersion()) {
      const { index, start, text: on } = this.draft
      const path = editor.query({ type: 'paragraphs' })[index].blockId.split('.').map(Number)
      this.draft = null
      this.share(
        editor,
        { do: 'add', at: { path, start, end: start + on.length }, author, date: now(), text: text.trim() },
        (id) => ({ do: 'delete', id, undo: true }),
        (id) => ({ do: 'restore', id }),
      )
      return
    }
    const thread: Thread = { ...this.note(text.trim(), author), replies: [], resolved: false, anchor: this.draft }
    this.threads = [...this.threads, thread].sort((a, b) => a.anchor.index - b.anchor.index || a.anchor.start - b.anchor.start)
    const index = this.threads.indexOf(thread)
    this.draft = null
    this.active = thread.id
    this.anchorsDirty = true
    this.edited(editor)
    this.record({ kind: 'post', thread, index })
  }

  reply(editor: Editor | null, id: string, text: string, author: string) {
    const t = this.threads.find((x) => x.id === id)
    if (!t || !text.trim()) return
    if (editor?.sharedVersion()) {
      this.share(
        editor,
        { do: 'add', root: id, author, date: now(), text: text.trim() },
        (id) => ({ do: 'delete', id, undo: true }),
        (id) => ({ do: 'restore', id }),
      )
      return
    }
    const reply = this.note(text.trim(), author)
    t.replies = [...t.replies, reply]
    this.threads = [...this.threads]
    this.edited(editor)
    this.record({ kind: 'reply', threadId: id, reply, index: t.replies.length - 1 })
  }

  resolve(editor: Editor | null, id: string, resolved: boolean) {
    if (!this.threads.some((t) => t.id === id && t.resolved !== resolved)) return
    if (editor?.sharedVersion()) {
      const op = (on: boolean): CommentOp => ({ do: 'resolve', id, on })
      this.share(editor, op(resolved), () => op(!resolved), () => op(resolved))
      return
    }
    this.threads = this.threads.map((t) => (t.id === id ? { ...t, resolved } : t))
    this.edited(editor)
    this.record({ kind: 'resolve', id, resolved })
  }

  remove(editor: Editor | null, id: string, replyId?: string) {
    const t = this.threads.find((x) => x.id === id)
    if (!t) return
    if (editor?.sharedVersion()) {
      const op: CommentOp = { do: 'delete', id: replyId ?? id }
      this.share(editor, op, (id) => ({ do: 'restore', id }), () => op)
      return
    }
    if (replyId) {
      const index = t.replies.findIndex((r) => r.id === replyId)
      const reply = t.replies[index]
      if (!reply) return
      const deleted = reply.inFile ? [reply.id] : []
      for (const d of deleted) this.deleted.add(d)
      this.threads = this.threads.map((x) => (x === t ? { ...t, replies: t.replies.filter((r) => r.id !== replyId) } : x))
      this.edited(editor)
      this.record({ kind: 'removeReply', threadId: id, reply, index, deleted })
      return
    }
    const index = this.threads.indexOf(t)
    const thread = structuredClone(t)
    const deleted = [t, ...t.replies].filter((n) => n.inFile).map((n) => n.id)
    for (const d of deleted) this.deleted.add(d)
    this.threads = this.threads.filter((x) => x !== t)
    this.lost.delete(id)
    this.anchorsDirty = true
    if (this.active === id) this.active = null
    this.edited(editor)
    this.record({ kind: 'removeThread', thread, index, deleted })
  }

  private insertThread(thread: Thread, index: number) {
    const copy = structuredClone(thread)
    this.threads = this.threads.filter((t) => t.id !== copy.id)
    this.threads.splice(Math.min(index, this.threads.length), 0, copy)
  }

  private dropThread(id: string) {
    this.threads = this.threads.filter((t) => t.id !== id)
    if (this.active === id) this.active = null
  }

  private insertReply(threadId: string, reply: Note, index: number) {
    const t = this.threads.find((x) => x.id === threadId)
    if (!t) return
    const copy = structuredClone(reply)
    t.replies = [...t.replies.filter((r) => r.id !== copy.id)]
    t.replies.splice(Math.min(index, t.replies.length), 0, copy)
    this.threads = [...this.threads]
  }

  private dropReply(threadId: string, replyId: string) {
    const t = this.threads.find((x) => x.id === threadId)
    if (!t) return
    t.replies = t.replies.filter((r) => r.id !== replyId)
    this.threads = [...this.threads]
  }

  /** Applies undo/redo payloads the engine handed back. */
  applyExternal(payloads: readonly string[], direction: 'undo' | 'redo', editor: Editor | null) {
    let changed = false
    for (const raw of payloads) {
      try {
        const op = JSON.parse(raw) as UndoOp
        const undoing = direction === 'undo'
        if (op.kind === 'shared') {
          editor?.comment(undoing ? op.undo : op.redo)
          continue
        }
        if (op.kind === 'post') {
          if (undoing) this.dropThread(op.thread.id)
          else this.insertThread(op.thread, op.index)
        } else if (op.kind === 'reply') {
          if (undoing) this.dropReply(op.threadId, op.reply.id)
          else this.insertReply(op.threadId, op.reply, op.index)
        } else if (op.kind === 'removeThread') {
          if (undoing) {
            this.insertThread(op.thread, op.index)
            for (const id of op.deleted) this.deleted.delete(id)
          } else {
            this.dropThread(op.thread.id)
            for (const id of op.deleted) this.deleted.add(id)
          }
        } else if (op.kind === 'removeReply') {
          if (undoing) {
            this.insertReply(op.threadId, op.reply, op.index)
            for (const id of op.deleted) this.deleted.delete(id)
          } else {
            this.dropReply(op.threadId, op.reply.id)
            for (const id of op.deleted) this.deleted.add(id)
          }
        } else if (op.kind === 'resolve') {
          const resolved = undoing ? !op.resolved : op.resolved
          this.threads = this.threads.map((t) => (t.id === op.id ? { ...t, resolved } : t))
        }
        changed = true
      } catch (error) {
        console.error('Could not undo a comment change', error)
      }
    }
    if (editor && this.showShared(editor)) return
    if (!changed) return
    this.touched = true
    this.editVersion++
    this.anchorsDirty = true
    this.onEdit(this.isDirty())
    if (editor) this.relocate(editor)
    this.emit()
  }

  /** Make a thread the current one, and show and select its text. */
  focus(editor: Editor | null, id: string | null, reveal = false) {
    this.active = id
    if (editor) {
      this.paint(editor)
      const t = this.threads.find((x) => x.id === id)
      if (reveal && t?.at?.length) {
        const { blockId, start, end } = t.at[0]
        editor.selectMatch({ blockId, start, end: t.resolved ? start : end })
      } else if (reveal && t) {
        const m = this.matchFor(editor, t.anchor)
        if (m && !t.resolved) editor.selectMatch(m)
        else if (t.anchor.paraId) editor.scrollToAnchor({ paraId: t.anchor.paraId })
      }
    }
    this.emit()
  }

  /**
   * The comments as `write` puts them in, or null before any has changed. A new thread's anchor
   * names a paragraph that's there: the nearest, when its own is gone.
   */
  private capture(editor: Editor) {
    if (!this.touched) return null
    this.relocate(editor)
    const paragraphs = editor.query({ type: 'paragraphs' })
    const there = new Set(paragraphs.map((p) => p.paraId))
    const threads = structuredClone(this.threads)
    for (const t of threads) {
      if (t.inFile || there.has(t.anchor.paraId)) continue
      t.anchor.paraId = paragraphs[Math.min(t.anchor.index, paragraphs.length - 1)]?.paraId ?? t.anchor.paraId
    }
    return { threads, deleted: new Set(this.deleted) }
  }

  /** The paragraphs a copy saved now has new threads' markers in, by id, for crash recovery. */
  markedParagraphs(editor: Editor): string[] | undefined {
    return this.capture(editor)?.threads.filter((t) => !t.inFile).map((t) => t.anchor.paraId)
  }

  /** The saved document with the threads written in: as they were with `bytes`, whatever is edited while it's written. */
  async write(editor: Editor, bytes: Uint8Array) {
    const shared = editor.shared()
    if (shared) {
      await this.loading
      if (!shared.notes.length && !shared.deleted.length && !Object.keys(shared.resolved).length) return bytes
      const { threads, deleted } = sharedThreads(this.file, shared)
      return writeComments(bytes, numbered(threads, shared), deleted)
    }
    const now = this.capture(editor)
    if (!now) return bytes
    if (!this.loaded) {
      await this.loading
      const known = new Set(now.threads.map((t) => t.id))
      now.threads.push(...this.threads.filter((t) => t.inFile && !known.has(t.id)))
    }
    return writeComments(bytes, now.threads, now.deleted)
  }
}

export function useComments(store: CommentStore) {
  useSyncExternalStore(store.subscribe, store.getVersion)
  return store
}

function when(date: string) {
  const d = new Date(date)
  if (!date || Number.isNaN(d.getTime())) return ''
  const minutes = (Date.now() - d.getTime()) / 60000
  if (minutes < 1) return 'Just now'
  if (minutes < 60) return `${Math.floor(minutes)} min ago`
  if (minutes < 60 * 24 && d.getDate() === new Date().getDate()) return d.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
  return d.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' })
}

/** A box to write a comment or reply in. ⌘↩ posts it, Escape cancels. */
function Composer({ placeholder, submitLabel, onSubmit, onCancel, autoFocus }: { placeholder: string; submitLabel: string; onSubmit: (text: string, author: string) => void; onCancel?: () => void; autoFocus?: boolean }) {
  const [text, setText] = useState('')
  const submit = async () => {
    if (!text.trim()) return
    const name = await askName('Your comments are signed with it.')
    if (!name) return
    onSubmit(text, name)
    setText('')
  }
  return (
    <div className="comment-composer" onClick={(e) => e.stopPropagation()}>
      <textarea
        className="comment-input"
        value={text}
        rows={2}
        placeholder={placeholder}
        autoFocus={autoFocus}
        onChange={(e) => setText(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
            e.preventDefault()
            void submit()
          } else if (e.key === 'Escape' && onCancel) {
            e.preventDefault()
            onCancel()
          }
        }}
      />
      <div className="row">
        <Button variant="primary" disabled={!text.trim()} onClick={() => void submit()}>
          {submitLabel}
        </Button>
        {onCancel && <Button onClick={onCancel}>Cancel</Button>}
      </div>
    </div>
  )
}

function NoteHead({ note, children }: { note: Note; children?: React.ReactNode }) {
  return (
    <div className="comment-head">
      <span className="comment-avatar">{initialsOf(note.author)}</span>
      <span className="comment-author" title={note.author}>
        {note.author}
      </span>
      <span className="comment-when">{when(note.date)}</span>
      {children}
    </div>
  )
}

function ThreadCard({ store, editor, thread }: { store: CommentStore; editor: Editor | null; thread: Thread }) {
  const ref = useRef<HTMLDivElement>(null)
  const active = store.active === thread.id
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: 'nearest' })
  }, [active])
  return (
    <div
      ref={ref}
      className={`comment ${active ? 'active' : ''} ${thread.resolved ? 'resolved' : ''}`}
      onClick={() => store.focus(editor, thread.id, true)}
    >
      <NoteHead note={thread}>
        <span className="comment-actions" onClick={(e) => e.stopPropagation()}>
          {thread.resolved ? (
            <IconButton label="Reopen" size="sm" onClick={() => store.resolve(editor, thread.id, false)}>
              <RotateCcw size={13} />
            </IconButton>
          ) : (
            <IconButton label="Resolve" size="sm" onClick={() => store.resolve(editor, thread.id, true)}>
              <Check size={13} />
            </IconButton>
          )}
          <IconButton label="Delete thread" size="sm" onClick={() => store.remove(editor, thread.id)}>
            <Trash2 size={13} />
          </IconButton>
        </span>
      </NoteHead>
      {thread.anchor.text && <div className={`comment-quote ${store.lost.has(thread.id) ? 'lost' : ''}`}>{thread.anchor.text}</div>}
      <div className="comment-text">{thread.text}</div>
      {thread.replies.map((r) => (
        <div key={r.id} className="comment-reply">
          <NoteHead note={r}>
            {active && (
              <span className="comment-actions" onClick={(e) => e.stopPropagation()}>
                <IconButton label="Delete reply" size="sm" onClick={() => store.remove(editor, thread.id, r.id)}>
                  <Trash2 size={13} />
                </IconButton>
              </span>
            )}
          </NoteHead>
          <div className="comment-text">{r.text}</div>
        </div>
      ))}
      {active && !thread.resolved && <Composer placeholder="Reply" submitLabel="Reply" onSubmit={(text, author) => store.reply(editor, thread.id, text, author)} />}
    </div>
  )
}

/** A thread shown over its text while the pointer rests on it; `at` is the highlighted line box. */
export function CommentPeek({ store, id, at }: { store: CommentStore; id: string; at: { left: number; top: number; bottom: number } }) {
  useComments(store)
  const thread = store.threads.find((t) => t.id === id)
  if (!thread) return null
  const replies = thread.replies.length
  // Under the line, or above it near the bottom of the window.
  const below = at.bottom + 180 < window.innerHeight
  return (
    <div
      className="comment-peek"
      role="tooltip"
      style={{ left: Math.max(8, Math.min(at.left, window.innerWidth - 300)), ...(below ? { top: at.bottom + 6 } : { bottom: window.innerHeight - at.top + 6 }) }}
    >
      <NoteHead note={thread} />
      <div className="comment-text">{thread.text}</div>
      {replies > 0 && <div className="comment-peek-more">{replies === 1 ? '1 reply' : `${replies} replies`}</div>}
    </div>
  )
}

/** The inspector's Comments section: add one on the selected text, and every thread in the document. */
export function CommentsSection({ store, editor, canAdd, children }: { store: CommentStore; editor: Editor | null; canAdd: boolean; children?: ReactNode }) {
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
          disabled={!canAdd || !editor}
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
          <div className="comment-quote">{store.draft.text}</div>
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
        <ThreadCard key={t.id} store={store} editor={editor} thread={t} />
      ))}
      {children}
    </Section>
  )
}
