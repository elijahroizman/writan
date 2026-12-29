import type { CommentEditor as Editor } from '../../engine/word/comments'
import { MessageSquarePlus } from 'lucide-react'
import type { ReactNode } from 'react'
import { IconButton, Section } from '../../components/ui'
import { Count } from '../blocks'
import { CommentCard, Composer, PeekCard, type PeekBox } from '../comments'
import { withKeys } from '../../state/shortcuts'
import type { Thread } from './commentXml'
import { CommentStore, useComments } from './commentStore'

export { CommentStore, useComments }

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
