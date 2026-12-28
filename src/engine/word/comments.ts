// What the comments panel (src/editors/docx/Comments.tsx) needs from the document: its comments
// and paragraphs, what's selected, and highlighting and selecting text.
// Offsets here are JavaScript string offsets into each paragraph's text.

import { sorted, type CommentOp, type EngineComment, type SharedComments } from '../../editors/docx/sharedComments'
import type { WordEngine } from './engine'

export interface ParagraphInfo {
  paraId: string
  text: string
  /** The paragraph's place in the body. */
  blockId: string
}

/** Some of a paragraph's text. */
export interface TextPart extends ParagraphInfo {
  start: number
}

export interface HighlightRange {
  /** What it belongs to: ranges can share one. */
  index: number
  blockId: string
  start: number
  end: number
}

export interface HighlightOptions {
  color: string
  activeColor?: string
  activeIndex?: number
}

export interface CommentEditor {
  /** Whether the document's file has comments at all. */
  hasComments(): boolean
  /** Starts keeping the file's comments. */
  keepComments(): void
  /** Two numbers that go up when a comment changes, and when one changes or moves. Null until there's a comment. */
  commentsVersion(): [number, number] | null
  comments(): SharedComments | null
  /** Does something to a comment. Answers its id, or null when it isn't there any more. */
  comment(op: CommentOp): string | null
  /** Whether the document lets people comment on it. */
  mayComment(): boolean
  paragraphs(): ParagraphInfo[]
  /** The selected text in the body, less what's empty. */
  selected(): TextPart[]
  select(from: { blockId: string; offset: number }, to: { blockId: string; offset: number }): void
  setHighlights(name: string, ranges: HighlightRange[], opts: HighlightOptions): void
  getHighlightsAt(x: number, y: number): { name: string; index: number; rect: { left: number; top: number; width: number; height: number } }[]
  /** Puts the keyboard back in the document. */
  focus(): void
}

const pathOf = (blockId: string) => blockId.split('.').map(Number)

/** The comments panel's view of an open document. */
export function commentEditor(engine: WordEngine): CommentEditor {
  let cache: { revision: number; paragraphs: ParagraphInfo[] } | null = null
  const paragraphs = () => {
    if (cache?.revision === engine.revision) return cache.paragraphs
    const list = (JSON.parse(engine.doc.paragraphs()) as { path: number[]; text: string; paraId?: string | null }[]).map((p) => ({
      // New paragraphs may not have an OOXML id yet. Use the same address everywhere.
      paraId: p.paraId ?? `#${p.path.join('.')}`,
      text: p.text,
      blockId: p.path.join('.'),
    }))
    cache = { revision: engine.revision, paragraphs: list }
    return list
  }
  return {
    hasComments: () => engine.doc.hasComments(),
    keepComments: () => engine.doc.keepComments(),
    commentsVersion: () => {
      const v = engine.doc.commentsVersion()
      return v ? [v[0], v[1]] : null
    },
    comments: () => {
      const json = engine.doc.comments()
      return json === undefined ? null : sorted(JSON.parse(json) as EngineComment[])
    },
    comment: (op) => engine.comment(op),
    mayComment: () => engine.doc.mayComment(),
    paragraphs,
    selected: () => {
      const sel = JSON.parse(engine.doc.selection()) as { anchor: [number[], number]; focus: [number[], number]; body: boolean }
      if (!sel.body) return []
      const list = paragraphs()
      const [a, b] = comparePos(sel.anchor, sel.focus) <= 0 ? [sel.anchor, sel.focus] : [sel.focus, sel.anchor]
      const ia = list.findIndex((x) => x.blockId === a[0].join('.'))
      const ib = list.findIndex((x) => x.blockId === b[0].join('.'))
      if (ia < 0) return []
      return list.slice(ia, ib + 1).flatMap((p, i) => {
        const start = i === 0 ? a[1] : 0
        const text = p.text.slice(start, ia + i === ib ? b[1] : undefined)
        return text ? [{ ...p, start, text }] : []
      })
    },
    select: (from, to) => void engine.runAndReveal({ cmd: 'select', anchor: [pathOf(from.blockId), from.offset], focus: [pathOf(to.blockId), to.offset] }),
    setHighlights: (name, ranges, opts) => {
      engine.markStyles[name] = { color: opts.color, activeColor: opts.activeColor, activeId: opts.activeIndex !== undefined && opts.activeIndex >= 0 ? String(opts.activeIndex) : undefined }
      engine.run({ cmd: 'setMarks', set: name, marks: ranges.map((r) => [String(r.index), pathOf(r.blockId), r.start, r.end]) })
    },
    getHighlightsAt: (x, y) => {
      const at = engine.pagePoint?.(x, y)
      const toClient = engine.toClient
      if (!at || !toClient) return []
      const out: { name: string; index: number; rect: { left: number; top: number; width: number; height: number } }[] = []
      for (const m of engine.marksOnPage(at.page)) {
        const [page, mx, my, mw, mh, set, id] = m
        if (page !== at.page || at.x < mx || at.x > mx + mw || at.y < my || at.y > my + mh) continue
        const tl = toClient(page, mx, my)
        const br = toClient(page, mx + mw, my + mh)
        out.push({ name: set, index: Number(id), rect: { left: tl.x, top: tl.y, width: br.x - tl.x, height: br.y - tl.y } })
      }
      return out
    },
    focus: () => engine.focus(),
  }
}

function comparePos(a: [number[], number], b: [number[], number]) {
  const n = Math.max(a[0].length, b[0].length)
  for (let i = 0; i < n; i++) {
    const d = (a[0][i] ?? -1) - (b[0][i] ?? -1)
    if (d) return d
  }
  return a[1] - b[1]
}
