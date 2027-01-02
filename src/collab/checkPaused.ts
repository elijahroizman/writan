// At launch: what the person has to hear about documents they were sharing, whose sharing is paused
// (src-tauri/src/collab/paused.rs). Usually nothing. They're asked before Writan deletes anything that
// may be the only copy of someone's changes.

import { showDialog } from '../lib/dialogs'
import { stripExtension } from '../lib/kinds'
import { showError } from '../lib/platform'
import { collabHooks } from '../state/workspace'
import { BUILD } from './version'

/** `Trouble` in paused.rs. */
interface Trouble {
  session: string
  /** Null when the session can't be read. */
  name: string | null
  kind: string | null
  /** Who has it for this person now. */
  at: string | null
  what: 'moved' | 'unsaved' | 'unreadable' | 'old'
}

const call = async <T>(cmd: string, args?: Record<string, unknown>) => (await import('@tauri-apps/api/core')).invoke<T>(cmd, args)

export async function checkPaused(): Promise<void> {
  const troubles = await call<Trouble[] | null>('collab_check_paused', { build: BUILD }).catch(() => null)
  // One at a time, so each is read before the next covers it.
  if (Array.isArray(troubles)) for (const trouble of troubles) await say(trouble)
  const waiting = await call<{ id: string; name: string }[] | null>('shared_kept_check').catch(() => null)
  if (Array.isArray(waiting)) for (const copy of waiting) await sayUnsent(copy)
  await collabHooks.bringLeft()
}

/** A copy of someone else's document, with changes they never got (`Waiting` in guests.rs). */
async function sayUnsent({ id, name }: { id: string; name: string }) {
  const title = `“${stripExtension(name)}”`
  const answer = await showDialog({
    kind: 'warning',
    unasked: true,
    title: `Delete your changes to ${title}?`,
    message: 'You haven’t opened it for two weeks, and the person sharing it never got your last changes. If you delete them, they’re gone.',
    buttons: [
      { label: 'Delete', value: 'delete', danger: true },
      { label: 'Keep', value: 'keep' },
      { label: 'Open', value: 'open', primary: true },
    ],
    cancelValue: 'keep',
  })
  if (answer === 'open') {
    if (!(await collabHooks.goOnKept(id))) showError(`Writan can’t open ${title}.`)
    return
  }
  await call(answer === 'delete' ? 'shared_kept_close' : 'shared_kept_longer', answer === 'delete' ? { id, forget: true } : { id }).catch((err) => showError(String(err), `Couldn’t ${answer === 'delete' ? 'delete' : 'keep'} your changes to ${title}`))
}

async function say({ session, name, at, what }: Trouble) {
  const title = name && `“${stripExtension(name)}”`
  if (what === 'unreadable') {
    await showDialog({
      kind: 'warning',
      unasked: true,
      title: 'Sharing can’t go on for one of your documents',
      message: 'Writan can’t read what it kept of the sharing, not even which document it was. The file is as it was last saved, and everyone else still has their own copy. To go on together, share it again.',
      buttons: [{ label: 'OK', value: 'ok', primary: true }],
      cancelValue: 'ok',
    })
    return
  }
  if (what === 'moved') {
    const open = await showDialog({
      kind: 'info',
      unasked: true,
      title: `${title} isn’t where it was`,
      message: 'You were sharing it, and its file was moved, renamed or deleted. Writan still has the shared version, with everyone’s changes. Open it to go on sharing, then save it where you want it.',
      buttons: [
        { label: 'Not now', value: 'no' },
        { label: 'Open shared version', value: 'open', primary: true },
      ],
      cancelValue: 'no',
    })
    if (open === 'open') await collabHooks.goOnApart(session)
    return
  }
  if (what === 'unsaved') {
    const answer = await showDialog({
      kind: 'info',
      unasked: true,
      title: `Go on sharing ${title}?`,
      message: at ? `It was never saved. ${at} has it for you, with everyone’s changes. If you delete it, you don’t get it back.` : 'It was never saved. Writan still has it, with everyone’s changes. If you delete it, it’s gone.',
      buttons: [
        { label: 'Delete', value: 'delete', danger: true },
        { label: 'Not now', value: 'no' },
        { label: 'Open', value: 'open', primary: true },
      ],
      cancelValue: 'no',
    })
    if (answer === 'open') await collabHooks.goOnApart(session)
    if (answer === 'delete') await call('collab_answer_paused', { session, delete: true }).catch((err) => showError(String(err), 'Couldn’t delete the shared version'))
    return
  }
  const answer = await showDialog({
    kind: 'warning',
    unasked: true,
    title: title ? `Delete the shared version of ${title}?` : 'Delete what’s left of a document you shared?',
    message: title
      ? `You haven’t opened it for two weeks. ${at ? `${at} has it for you, with changes your file may not have. If you delete it, you don’t get them.` : 'It has changes the file may not have. If you delete it, sharing ends and those changes are gone.'}`
      : 'Writan can’t read it. It may have changes that are nowhere else.',
    buttons: [
      { label: 'Delete', value: 'delete', danger: true },
      { label: 'Keep', value: 'keep', ...(title ? {} : { primary: true }) },
      ...(title ? [{ label: 'Open shared version', value: 'open', primary: true }] : []),
    ],
    cancelValue: 'keep',
  })
  if (answer === 'open') return void (await collabHooks.goOnApart(session))
  await call('collab_answer_paused', { session, delete: answer === 'delete' }).catch((err) => showError(String(err), 'Couldn’t change the shared version'))
}
