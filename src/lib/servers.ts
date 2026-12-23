// Servers reached with ssh (src-tauri/src/remote/ssh.rs, docs/internals/servers.md): adding one,
// how each one's connection is, and ssh's questions. Their files have `remote:` paths and open like
// a paired computer's (lib/remote.ts).

import { create } from 'zustand'
import { useFolder } from '../state/folder'
import { retryAutosave } from './autosave'
import { isMac, isTauri } from './platform'
import { type Machine, onMachine, parseRemotePath, useRemote } from './remote'
import { diskDigest, reloadClean, useWorkspace } from '../state/workspace'

export interface ServerState {
  state: 'connecting' | 'online' | 'offline' | 'signIn'
  /** What ssh said, when it isn't online. */
  error?: string | null
}

/** Something ssh asks before it signs in. A `notice` needs no answer, like touching a security key. */
export interface Question {
  question: string
  host: string
  text: string
  kind: 'secret' | 'yesNo' | 'notice'
}

type RemoteEvent =
  | ({ type: 'state'; id: string } & ServerState)
  | ({ type: 'question' } & Question)
  | { type: 'questionGone'; question: string }
  | { type: 'progress'; path: string; done: number; total: number }
  | { type: 'changed'; path: string; sha256: string | null }

interface Servers {
  states: Record<string, ServerState>
  questions: Question[]
  /** Big files on their way, by path. */
  transfers: Record<string, { done: number; total: number }>
}

export const useServers = create<Servers>(() => ({ states: {}, questions: [], transfers: {} }))

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<T>(cmd, args)
}

/** The hosts in ~/.ssh/config. */
export const knownHosts = () => call<string[]>('server_hosts')

/** Signs in to `host`, puts Writan's helper there and remembers it. */
export async function addServer(host: string): Promise<Machine> {
  const machine = await call<Machine>('server_add', { host })
  await useRemote.getState().load()
  return machine
}

/** Connects now, and lets ssh ask for what it needs. Rejects with what ssh said. */
export async function retryServer(id: string): Promise<void> {
  await call<void>('server_retry', { id })
  // A failed save marks it offline (state/serverTabs.ts). If the connection was there all along, no event says so.
  if (useServers.getState().states[id]?.state !== 'online') onEvent({ type: 'state', id, state: 'online' })
}

/** What ssh said, and what may be behind it when macOS could be the reason. The server could also just be off. */
export const withNetworkHint = (said: string) =>
  isMac && /no route to host/i.test(said)
    ? `${said}\nmacOS may be keeping Writan off your local network. If it asks, choose Allow. Otherwise turn on Writan in System Settings › Privacy & Security › Local Network. Then try again.`
    : said

export function answerQuestion(question: string, answer: string | null) {
  useServers.setState((s) => ({ questions: s.questions.filter((q) => q.question !== question) }))
  void call('server_answer', { question, answer })
}

/** The timers that take a finished or stuck transfer off the list. */
const ended = new Map<string, number>()

function progress(path: string, done: number, total: number) {
  window.clearTimeout(ended.get(path))
  const remove = () => {
    ended.delete(path)
    useServers.setState(({ transfers: { [path]: _, ...transfers } }) => ({ transfers }))
  }
  if (done >= total) return remove()
  ended.set(path, window.setTimeout(remove, 20_000))
  useServers.setState((s) => ({ transfers: { ...s.transfers, [path]: { done, total } } }))
}

function onEvent(e: RemoteEvent) {
  if (e.type === 'state') {
    useServers.setState((s) => ({ states: { ...s.states, [e.id]: { state: e.state, error: e.error } } }))
    if (e.state !== 'online') return
    retryAutosave((tab) => onMachine(tab.path, e.id))
    // The sidebar couldn't read its folders, or they changed meanwhile.
    if (onMachine(useFolder.getState().root, e.id)) useFolder.getState().refresh()
  } else if (e.type === 'question') {
    useServers.setState((s) => ({ questions: [...s.questions.filter((q) => q.question !== e.question), { question: e.question, host: e.host, text: e.text, kind: e.kind }] }))
  } else if (e.type === 'questionGone') {
    useServers.setState((s) => ({ questions: s.questions.filter((q) => q.question !== e.question) }))
  } else if (e.type === 'progress') progress(e.path, e.done, e.total)
  else void changed(e.path, e.sha256)
}

/** Another program saved the file. A tab with nothing unsaved shows the new version; one with unsaved edits asks at its next save. */
async function changed(path: string, sha256: string | null) {
  if (!sha256) return
  for (const tab of useWorkspace.getState().tabs) {
    // Its own save is told too.
    if (tab.path !== path || tab.dirty || tab.deferred || (await diskDigest(tab.id)) === sha256) continue
    await reloadClean(tab.id)
  }
}

/** Listens to the servers, and tells the app which of their files are open. Returns the undo. */
export function startServers(): () => void {
  if (!isTauri) return () => {}
  let stopped = false
  void import('@tauri-apps/api/core').then(({ Channel }) => {
    if (stopped) return
    void call('remote_events', { events: new Channel<RemoteEvent>((e) => !stopped && onEvent(e)) }).catch(() => {})
  })
  let watched = ''
  const watch = () => {
    const paths = [...new Set(useWorkspace.getState().tabs.flatMap((t) => (t.path && parseRemotePath(t.path) ? [t.path] : [])))].sort()
    const key = paths.join('\n')
    if (key === watched) return
    watched = key
    void call('remote_watch', { paths }).catch(() => {})
  }
  watch()
  const unsubscribe = useWorkspace.subscribe((now, before) => now.tabs !== before.tabs && watch())
  // Connects them all, so that opening something from one never waits for it.
  const wake = () => {
    if (document.visibilityState === 'visible') void call('remote_wake').catch(() => {})
  }
  wake()
  window.addEventListener('focus', wake)
  window.addEventListener('online', wake)
  document.addEventListener('visibilitychange', wake)
  return () => {
    stopped = true
    unsubscribe()
    window.removeEventListener('focus', wake)
    window.removeEventListener('online', wake)
    document.removeEventListener('visibilitychange', wake)
  }
}
