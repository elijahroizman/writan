import { MessageSquarePlus } from 'lucide-react'
import { memo, useEffect, useRef } from 'react'
import { IconButton, Section } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { CommentTarget, CommentTask, SlideComment, SlideCommentOp, SlidesEngine } from '../../engine/slides/engine'
import { useName } from '../../state/name'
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

const day = (due: string) => new Date(`${due}T00:00`).toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: 'numeric' })

function taskSaid({ to, due, done }: CommentTask) {
  const who = to.length ? `Assigned to ${to.join(', ')}` : ''
  return [who, due && `${who ? 'due' : 'Due'} ${day(due)}`, done && 'done'].filter(Boolean).join(', ').replace(/^done/, 'Done')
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
          note={c.task && <div className="comment-quote task">{taskSaid(c.task)}</div>}
        />
      ))}
    </Section>
  )
})
