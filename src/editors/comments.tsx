// Comments as every editor shows them: a thread in the inspector, the box to write one in, and the
// card over what it's on. Where they're kept, and what they're on, is each editor's.

import { Check, Pencil, RotateCcw, SmilePlus, Trash2 } from 'lucide-react'
import type { ReactNode } from 'react'
import { useEffect, useRef, useState } from 'react'
import { Button, IconButton, PopoverMenu, TextArea } from '../components/ui'
import { initialsOf } from '../lib/initials'
import { when } from '../lib/when'
import { askName, useName } from '../state/name'
import './comments.css'

/** A comment or a reply. */
export interface Post {
  id: string
  author: string
  /** Empty when it's not known. */
  date: string
  text: string
  /** Each an emoji, and who reacted with it. */
  reactions?: { emoji: string; by: string[] }[]
}

export interface PostThread extends Post {
  replies: Post[]
  resolved: boolean
}

/** What the pointer rests on, in the window. */
export type PeekBox = { left: number; top: number; bottom: number }

/** A box to write a comment or reply in, or to change one (`initial`), which nobody has to sign. ⌘↩ posts it, Escape cancels. */
export function Composer({ placeholder, submitLabel, initial, onSubmit, onCancel, autoFocus }: { placeholder: string; submitLabel: string; initial?: string; onSubmit: (text: string, author: string) => void; onCancel?: () => void; autoFocus?: boolean }) {
  const [text, setText] = useState(initial ?? '')
  const submit = async () => {
    if (!text.trim()) return
    const name = initial === undefined ? await askName('Your comments are signed with it.') : ''
    if (name === null) return
    onSubmit(text, name)
    setText('')
  }
  return (
    <div className="comment-composer" onClick={(e) => e.stopPropagation()}>
      <TextArea
        value={text}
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

function PostHead({ post, children }: { post: Post; children?: ReactNode }) {
  return (
    <div className="comment-head">
      <span className="comment-avatar">{initialsOf(post.author)}</span>
      <span className="comment-author" title={post.author}>
        {post.author}
      </span>
      <span className="comment-when">{when(post.date)}</span>
      {children && (
        <span className="comment-actions" onClick={(e) => e.stopPropagation()}>
          {children}
        </span>
      )}
    </div>
  )
}

const EMOJI = [
  ['👍', 'Thumbs up'],
  ['❤️', 'Heart'],
  ['😄', 'Laugh'],
  ['🎉', 'Celebrate'],
  ['😮', 'Surprise'],
  ['😢', 'Sad'],
]

/** What people reacted to a comment or reply with. A click adds yours, or takes it back. */
function Reactions({ post, add, onReact }: { post: Post; add: boolean; onReact: (emoji: string, on: boolean, author: string) => void }) {
  const me = useName((s) => s.name)
  const [menu, setMenu] = useState<{ x: number; y: number; opener: HTMLElement } | null>(null)
  const all = post.reactions ?? []
  if (!all.length && !add) return null
  const react = async (emoji: string) => {
    const name = await askName('Your reactions are signed with it.')
    if (name) onReact(emoji, !all.some((r) => r.emoji === emoji && r.by.includes(name)), name)
  }
  return (
    <div className="comment-reactions" onClick={(e) => e.stopPropagation()}>
      {all.map(({ emoji, by }) => {
        const who = by.map((n) => n || 'Someone').join(', ')
        return (
          <button key={emoji} type="button" className="comment-reaction" aria-pressed={!!me && by.includes(me)} aria-label={`${emoji} ${who}`} title={who} onClick={() => void react(emoji)}>
            {emoji} {by.length}
          </button>
        )
      })}
      {add && (
        <IconButton
          label="React"
          size="sm"
          aria-haspopup="menu"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            setMenu({ x: r.left, y: r.bottom + 4, opener: e.currentTarget })
          }}
        >
          <SmilePlus size={13} />
        </IconButton>
      )}
      {menu && <PopoverMenu anchor={menu} opener={menu.opener} onClose={() => setMenu(null)} items={EMOJI.map(([emoji, label]) => ({ label, icon: <span>{emoji}</span>, onSelect: () => void react(emoji) }))} />}
    </div>
  )
}

/** A thread in the inspector. What it can't do, such as answer a note, it has no button for. */
export function CommentCard({
  thread,
  active,
  quote,
  lost,
  onPick,
  onResolve,
  onRemove,
  removeLabel = 'Delete thread',
  onReply,
  onEdit,
  canEdit,
  text,
  tools,
  note,
  onReact,
  editing: asked,
}: {
  thread: PostThread
  active: boolean
  /** What it's on. */
  quote?: string
  /** That's gone. */
  lost?: boolean
  onPick: () => void
  onResolve?: (resolved: boolean) => void
  /** Deletes a reply, or the thread. */
  onRemove?: (replyId?: string) => void
  removeLabel?: string
  onReply?: (text: string, author: string) => void
  onEdit?: (text: string, replyId?: string) => void
  canEdit?: (post: Post) => boolean
  /** The comment's text when it's formatted, and what formats it. */
  text?: ReactNode
  tools?: ReactNode
  /** More about the thread, under what it says. */
  note?: ReactNode
  onReact?: (emoji: string, on: boolean, author: string, replyId?: string) => void
  /** Someone asked to change it. New each time. */
  editing?: object | null
}) {
  const ref = useRef<HTMLDivElement>(null)
  const [editing, setEditing] = useState<string | null>(null)
  useEffect(() => {
    if (active) ref.current?.scrollIntoView({ block: 'nearest' })
    else setEditing(null)
  }, [active])
  useEffect(() => {
    if (asked) setEditing(thread.id)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [asked])
  const editButton = (post: Post) =>
    active && onEdit && canEdit?.(post) && editing !== post.id ? (
      <IconButton label="Edit" size="sm" onClick={() => setEditing(post.id)}>
        <Pencil size={13} />
      </IconButton>
    ) : null
  const body = (post: Post, replyId?: string) =>
    editing === post.id && onEdit ? (
      <Composer
        autoFocus
        placeholder="Comment"
        submitLabel="Save"
        initial={post.text}
        onSubmit={(text) => {
          setEditing(null)
          onEdit(text, replyId)
        }}
        onCancel={() => setEditing(null)}
      />
    ) : (
      <>
        <div className="comment-text">{(!replyId && text) || post.text}</div>
        {onReact && <Reactions post={post} add={active} onReact={(emoji, on, author) => onReact(emoji, on, author, replyId)} />}
        {!replyId && note}
        {!replyId && active && tools}
      </>
    )
  return (
    <div ref={ref} className={`comment ${active ? 'active' : ''} ${thread.resolved ? 'resolved' : ''}`} onClick={onPick}>
      <PostHead post={thread}>
        {editButton(thread)}
        {onResolve &&
          (thread.resolved ? (
            <IconButton label="Reopen" size="sm" onClick={() => onResolve(false)}>
              <RotateCcw size={13} />
            </IconButton>
          ) : (
            <IconButton label="Resolve" size="sm" onClick={() => onResolve(true)}>
              <Check size={13} />
            </IconButton>
          ))}
        {onRemove && (
          <IconButton label={removeLabel} size="sm" onClick={() => onRemove()}>
            <Trash2 size={13} />
          </IconButton>
        )}
      </PostHead>
      {quote && <div className={`comment-quote ${lost ? 'lost' : ''}`}>{quote}</div>}
      {body(thread)}
      {thread.replies.map((r) => (
        <div key={r.id} className="comment-reply">
          <PostHead post={r}>
            {active && (
              <>
                {editButton(r)}
                {onRemove && (
                  <IconButton label="Delete reply" size="sm" onClick={() => onRemove(r.id)}>
                    <Trash2 size={13} />
                  </IconButton>
                )}
              </>
            )}
          </PostHead>
          {body(r, r.id)}
        </div>
      ))}
      {active && !thread.resolved && onReply && <Composer placeholder="Reply" submitLabel="Reply" onSubmit={onReply} />}
    </div>
  )
}

/** A thread shown over what it's on while the pointer rests there. */
export function PeekCard({ thread, at, text }: { thread: PostThread; at: PeekBox; text?: ReactNode }) {
  const replies = thread.replies.length
  // Under it, or above it near the bottom of the window.
  const below = at.bottom + 180 < window.innerHeight
  return (
    <div
      className="comment-peek"
      role="tooltip"
      style={{ left: Math.max(8, Math.min(at.left, window.innerWidth - 300)), ...(below ? { top: at.bottom + 6 } : { bottom: window.innerHeight - at.top + 6 }) }}
    >
      <PostHead post={thread} />
      <div className="comment-text">{text ?? thread.text}</div>
      {replies > 0 && <div className="comment-peek-more">{replies === 1 ? '1 reply' : `${replies} replies`}</div>}
    </div>
  )
}
