import { MessageSquarePlus, StickyNote } from 'lucide-react'
import { memo, useCallback, useEffect, useRef, useState } from 'react'
import { IconButton, Section } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { CellComment, CellCommentOp, SheetsEngine } from '../../engine/sheets/engine'
import { columnName } from '../../engine/sheets/engine'
import { quoteSheet } from '../../engine/sheets/formula'
import { NoteText } from '../../engine/sheets/noteLook'
import { useName } from '../../state/name'
import { withKeys } from '../../state/shortcuts'
import { Act, ActGrid, Count } from '../blocks'
import { CommentCard, Composer, PeekCard, type PeekBox, type Post } from '../comments'
import { NoteTools } from './NoteTools'

/** More cards than this push the sections under them out of reach. The rest show once asked for. */
const MOST = 20
const NONE: CellComment[] = []

export const cellName = (row: number, col: number) => `${columnName(col)}${row + 1}`

const covers = (c: CellComment, row: number, col: number) => row >= c.row && row <= c.end[0] && col >= c.col && col <= c.end[1]

/** The comment on the picked cell. */
export function commentAt(engine: SheetsEngine): CellComment | undefined {
  const { sheet, focus: [row, col] } = engine.state
  return engine.commentsOf(sheet).find((c) => covers(c, row, col))
}

/** What's being written. A new one each time, as the engine has its cell. */
export interface DraftComment {
  note: boolean
}

export interface CommentActions {
  add: (note: boolean) => void
  run: (op: CellCommentOp) => void
  /** Puts in what was written, or keeps it to copy when its cell was deleted. */
  post: (text: string, author: string) => void
  cancel: () => void
}

/** The inspector's Comments section: add one on the picked cell, and every comment and note on the sheet. */
export const CommentsSection = memo(function CommentsSection({ engine, draft, editing, actions }: { engine: SheetsEngine; draft: DraftComment | null; editing: { id: string } | null; actions: CommentActions }) {
  const { list, sheet, row, col, csv, at } = useEngineSelector(
    engine,
    (e) => ({
      list: e.commentsOf(e.state.sheet),
      sheet: e.state.sheet,
      row: e.state.focus[0],
      col: e.state.focus[1],
      csv: e.state.csv,
      // Someone's rows and columns move it.
      at: draft ? e.doc.draftCell().join() : '',
    }),
    { list: NONE, sheet: 0, row: 0, col: 0, csv: false, at: '' },
  )
  const name = useName((s) => s.name)
  const [all, setAll] = useState(false)
  useEffect(() => setAll(false), [sheet])
  // Adding on another cell takes along what's written so far, and the keyboard goes back to it.
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (draft) box.current?.querySelector('textarea')?.focus()
  }, [draft])
  const open = list.filter((c) => !c.resolved).length
  const taken = list.some((c) => covers(c, row, col))
  const [on, r, c] = at.split(',').map(Number)
  const notes = list.filter((c) => c.note)
  const allShown = notes.every((c) => c.look?.shown)
  const shown = all || list.length <= MOST ? list : list.filter((c, i) => i < MOST || covers(c, row, col))
  return (
    <Section
      title="Comments"
      actions={
        <span className="block-head-end">
          <Count n={open} />
          <IconButton
            label={withKeys('Add comment', 'xlsx.comment')}
            title={csv ? 'CSV files hold only cells. Save as an Excel workbook to add comments.' : undefined}
            size="sm"
            disabled={csv || taken}
            onMouseDown={(e) => e.preventDefault() /* the cells keep the keyboard */}
            onClick={() => actions.add(false)}
          >
            <MessageSquarePlus size={14} />
          </IconButton>
        </span>
      }
    >
      {draft && (
        <div className="comment active" ref={box}>
          <div className={`comment-quote ${at ? '' : 'lost'}`}>{at ? `${on === sheet ? '' : `${quoteSheet(engine.sheets[on]?.name ?? '')}!`}${cellName(r, c)}` : 'Deleted cell'}</div>
          <Composer autoFocus placeholder={draft.note ? 'Add a note' : 'Add a comment'} submitLabel={draft.note ? 'Add note' : 'Comment'} onSubmit={actions.post} onCancel={actions.cancel} />
        </div>
      )}
      {shown.map((c) => (
        <CellCard key={c.id} engine={engine} comment={c} active={covers(c, row, col)} name={name} editing={editing?.id === c.id ? editing : null} actions={actions} />
      ))}
      {notes.length > 1 && (
        <ActGrid columns={1}>
          <Act icon={<StickyNote size={15} />} label={allShown ? 'Hide all notes' : 'Show all notes'} onClick={() => actions.run({ do: 'showAll', shown: !allShown })} />
        </ActGrid>
      )}
      {shown.length < list.length && (
        <ActGrid columns={1}>
          <Act icon={null} label={`Show ${list.length - shown.length} more`} onClick={() => setAll(true)} />
        </ActGrid>
      )}
    </Section>
  )
})

const CellCard = memo(function CellCard({ engine, comment: c, active, name, editing, actions }: { engine: SheetsEngine; comment: CellComment; active: boolean; name: string; editing: object | null; actions: CommentActions }) {
  const cell = cellName(c.row, c.col)
  return (
    <CommentCard
      thread={c}
      active={active}
      quote={c.note ? `${cell} · Note` : cell}
      onPick={() => engine.run({ cmd: 'select', sheet: engine.state.sheet, anchor: [c.row, c.col], focus: [c.row, c.col] })}
      onResolve={c.note ? undefined : (resolved) => actions.run({ do: 'resolve', on: c.id, resolved })}
      onRemove={(post) => actions.run({ do: 'delete', on: c.id, post })}
      removeLabel={c.note ? 'Delete note' : 'Delete thread'}
      onReply={c.note ? undefined : (text, author) => actions.run({ do: 'reply', on: c.id, text, author })}
      onEdit={(text, post) => actions.run({ do: 'edit', on: c.id, post, text })}
      // As in Excel: anyone changes a note, and only who wrote it a comment.
      canEdit={(post: Post) => c.note || post.author === name}
      text={c.look?.runs && <NoteText note={c} />}
      tools={c.look && !engine.readOnly && <NoteTools note={c} run={actions.run} />}
      editing={editing}
    />
  )
})

/** Shows a cell's comment while the pointer rests on it. `hover` takes the cell under the pointer and its box. */
export function useCellPeek(engine: SheetsEngine) {
  const [peek, setPeek] = useState<{ id: string; at: PeekBox } | null>(null)
  const over = useRef<string | null>(null)
  const timer = useRef(0)
  const showing = useRef(false)
  useEffect(() => () => window.clearTimeout(timer.current), [])
  const hover = useCallback(
    (cell: [number, number] | null, box?: (r0: number, c0: number, r1: number, c1: number) => PeekBox) => {
      const c = cell && engine.commentsOf(engine.state.sheet).find((c) => covers(c, cell[0], cell[1]))
      if ((c?.id ?? null) === over.current) return
      over.current = c?.id ?? null
      window.clearTimeout(timer.current)
      // One that always shows is there already.
      if (!c || !box || c.look?.shown) return setPeek(null)
      const at = box(c.row, c.col, ...c.end)
      // From one to the next, it follows at once.
      timer.current = window.setTimeout(() => setPeek({ id: c.id, at }), showing.current ? 0 : 350)
    },
    [engine],
  )
  showing.current = !!peek
  // The cell isn't under the pointer any more, or its comment is gone.
  const { sheet } = engine.state
  const thread = peek ? engine.commentsOf(sheet).find((c) => c.id === peek.id) : undefined
  const cell = thread && [thread.row, thread.col, ...thread.end].join()
  const was = useRef(cell)
  useEffect(() => {
    if (was.current && was.current !== cell) hover(null)
    was.current = cell
  }, [hover, cell])
  useEffect(() => hover(null), [hover, sheet, engine.gridRevision])
  return { hover, card: peek && thread ? <PeekCard thread={thread} at={peek.at} text={thread.look?.runs && <NoteText note={thread} />} /> : null }
}
