import { MessageSquarePlus } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import { Checkbox, IconButton, Section, SelectField, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { CommentTarget, CommentTask, SlideComment, SlideCommentOp, SlidesEngine } from '../../engine/slides/engine'
import { askName, useName } from '../../state/name'
import { withKeys } from '../../state/shortcuts'
import { Count } from '../blocks'
import { CommentCard, Composer } from '../comments'

const NONE: SlideComment[] = []

/** What's being written, and on which slide. A new one each time. */
export interface DraftComment {
  slide: string
  target: CommentTarget
}

export interface CommentActions {
  add: () => void
  /** Shows one, with the shape it's on selected; null for none. */
  pick: (id: string | null) => void
  run: (op: SlideCommentOp) => void
  /** Puts in what was written, or keeps it to copy when its slide was deleted. */
  post: (text: string, author: string) => void
  cancel: () => void
}

/** Everyone who wrote, reacted or has something to do in a deck's comments. */
function people(engine: SlidesEngine): string[] {
  const names = new Set<string>()
  for (const c of engine.slides.flatMap((s) => s.comments ?? [])) {
    for (const p of [c, ...c.replies]) [p.author, ...(p.reactions ?? []).flatMap((r) => r.by)].forEach((n) => names.add(n))
    c.task?.to.forEach((n) => names.add(n))
  }
  names.delete('')
  return [...names].sort((a, b) => a.localeCompare(b))
}

const day = (due: string) => new Date(`${due}T00:00`).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })

function taskSaid({ to, due, done }: CommentTask) {
  const who = to.length ? `Assigned to ${to.join(', ')}` : ''
  return [who, due && `${who ? 'due' : 'Due'} ${day(due)}`, done && 'done'].filter(Boolean).join(', ').replace(/^done/, 'Done')
}

/** A year typed a digit at a time isn't a day yet, so it counts from 2000 on. */
function DueField({ due, onChange }: { due: string | undefined; onChange: (due: string | undefined) => void }) {
  const [draft, setDraft] = useState(due ?? '')
  useEffect(() => setDraft(due ?? ''), [due])
  return (
    <TextField
      label="Due"
      type="date"
      value={draft}
      onChange={(e) => {
        const day = e.currentTarget.value
        setDraft(day)
        if (day >= '2000') onChange(day)
      }}
      onBlur={() => !draft && due && onChange(undefined)}
    />
  )
}

const OTHER = '+'

/** Who a comment is for, by when, and whether it's done. */
function TaskFields({ task, names, onChange }: { task: CommentTask | undefined; names: string[]; onChange: (task: CommentTask | null) => void }) {
  const [asking, setAsking] = useState(false)
  const now = task ?? { to: [], done: false }
  const together = now.to.join(', ')
  const all = [...new Set([...(together ? [together] : []), ...names])]
  const give = (name: string) => {
    setAsking(false)
    if (name) onChange({ ...now, to: name === together ? now.to : [name] })
  }
  return (
    <div className="note-tools" onClick={(e) => e.stopPropagation()}>
      {asking ? (
        <TextField
          label="Assigned to"
          autoFocus
          onBlur={(e) => give(e.currentTarget.value.trim())}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.currentTarget.blur()
            else if (e.key === 'Escape') setAsking(false)
          }}
        />
      ) : (
        <SelectField
          label="Assigned to"
          value={together}
          options={[{ value: '', label: 'Nobody' }, ...all.map((n) => ({ value: n, label: n })), { value: OTHER, label: 'Someone else…' }]}
          onChange={(name) => (name === OTHER ? setAsking(true) : name ? give(name) : onChange(null))}
        />
      )}
      {task && (
        <>
          <DueField due={task.due} onChange={(due) => onChange({ ...task, due })} />
          <Checkbox label="Done" checked={task.done} onChange={(done) => onChange({ ...task, done })} />
        </>
      )}
    </div>
  )
}

/** The inspector's Comments section: add one on what's selected, and every comment on the slide. */
export const CommentsSection = memo(function CommentsSection({ engine, draft, picked, actions }: { engine: SlidesEngine; draft: DraftComment | null; picked: string | null; actions: CommentActions }) {
  const { list, slide } = useEngineSelector(
    engine,
    (e) => {
      const slide = e.slides[e.state.active]
      return { list: slide?.comments ?? NONE, slide: slide?.id }
    },
    { list: NONE, slide: undefined as string | undefined },
  )
  const name = useName((s) => s.name)
  const assign = async (on: string, task: CommentTask | null) => {
    const author = await askName('What you assign is signed with it.')
    if (author) actions.run({ do: 'assign', on, task, author })
  }
  // Adding on something else takes along what's written so far, and the keyboard goes back to it.
  const box = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (draft) box.current?.querySelector('textarea')?.focus()
  }, [draft])
  return (
    <Section
      title="Comments"
      actions={
        <span className="block-head-end">
          <Count n={list.filter((c) => !c.resolved).length} />
          <IconButton label={withKeys('Add comment', 'pptx.comment')} size="sm" onMouseDown={(e) => e.preventDefault() /* the slide keeps the keyboard */} onClick={actions.add}>
            <MessageSquarePlus size={14} />
          </IconButton>
        </span>
      }
    >
      {draft && (
        <div className="comment active" ref={box}>
          {(draft.target.quote || draft.slide !== slide) && <div className="comment-quote">{draft.target.quote || 'Another slide'}</div>}
          <Composer autoFocus placeholder="Add a comment" submitLabel="Comment" onSubmit={actions.post} onCancel={actions.cancel} />
        </div>
      )}
      {list.map((c) => (
        <CommentCard
          key={c.id}
          thread={c}
          active={c.id === picked}
          quote={c.lost ? c.quote || 'Deleted object' : c.quote}
          lost={c.lost}
          onPick={() => actions.pick(c.id)}
          onResolve={(resolved) => actions.run({ do: 'resolve', on: c.id, resolved })}
          onRemove={(post) => actions.run({ do: 'delete', on: c.id, post })}
          onReply={(text, author) => actions.run({ do: 'reply', on: c.id, text, author })}
          onEdit={(text, post) => actions.run({ do: 'edit', on: c.id, post, text })}
          // As in PowerPoint: only who wrote it.
          canEdit={(post) => post.author === name}
          onReact={(emoji, react, author, post) => actions.run({ do: 'react', on: c.id, post, emoji, react, author })}
          note={c.task && c.id !== picked && <div className="comment-quote task">{taskSaid(c.task)}</div>}
          tools={c.id === picked && <TaskFields task={c.task} names={[...new Set([...(name ? [name] : []), ...people(engine)])]} onChange={(task) => void assign(c.id, task)} />}
        />
      ))}
    </Section>
  )
})
