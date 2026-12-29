// Files on the person's other computers (src-tauri/src/remote). A file there has a path like
// `remote:<machine id>:/home/eli/reports/a.md`, which the file commands (read_file, write_file,
// list_dir…) take as they take a local one, so tabs, the folder sidebar and autosave work on it
// unchanged. The other computer reads and writes the file.

import { create } from 'zustand'
import { useAi } from '../state/ai'
import { isTauri, tildify } from './platform'

const PREFIX = 'remote:'

export interface Machine {
  id: string
  name: string
  /** `ssh`: a server (lib/servers.ts). `paired`: a computer added with a code. */
  kind?: 'ssh' | 'paired'
  /** Added before a code went one way: each computer opens the other's files. */
  bothWays?: boolean
}

/** This computer's side: its name to others, the folders it lets them open, and who opens whose. */
export interface RemoteStatus {
  name: string
  /** It shares its whole home folder rather than only `folders`. */
  allFolders: boolean
  folders: string[]
  /** The computers this one opens files on. */
  machines: Machine[]
  /** The computers that open this one's. */
  letIn?: Machine[]
}

export interface RemoteFolder {
  name: string
  /** Already a `remote:` path. */
  path: string
}

export type PairEvent =
  /** `words`: what the other computer shows too, to compare before allowing it. Its person is asked as well. */
  | { type: 'request'; request: string; name: string; words: string }
  /** That computer stopped waiting. */
  | { type: 'gone'; request: string }
  | { type: 'paired'; machine: Machine }
  | { type: 'error'; message: string }

export const isRemotePath = (path: string | null | undefined): path is string => !!path && path.startsWith(PREFIX)

/** The machine and its own path, for a `remote:` path. */
export function parseRemotePath(path: string): { id: string; path: string } | null {
  if (!isRemotePath(path)) return null
  const rest = path.slice(PREFIX.length)
  const at = rest.indexOf(':')
  if (at <= 0) return null
  return { id: rest.slice(0, at), path: rest.slice(at + 1) }
}

export const remotePath = (id: string, path: string) => `${PREFIX}${id}:${path}`

/** Whether `path` is the whole home folder of an account on another computer. */
export const isOthersHome = (path: string) => /^(\/(var\/)?home\/[^/]+|\/root|\/Users\/[^/]+|[a-z]:\\Users\\[^\\]+)[\\/]*$/i.test(parseRemotePath(path)?.path ?? '')

/** An absolute path a document names, on the computer the document is on. */
export function onSameMachine(docPath: string, absolute: string): string {
  const remote = parseRemotePath(docPath)
  return remote ? remotePath(remote.id, absolute) : absolute
}

/** Whether `path` is on machine `id`. */
export const onMachine = (path: string | null | undefined, id: string) => parseRemotePath(path ?? '')?.id === id

interface RemoteState {
  status: RemoteStatus | null
  /** Reads this computer's side again. */
  load(): Promise<RemoteStatus | null>
  set(status: RemoteStatus): void
}

export const useRemote = create<RemoteState>((set) => ({
  status: null,
  load: async () => {
    if (!isTauri) return null
    try {
      const status = await call<RemoteStatus>('remote_status')
      set({ status })
      return status
    } catch {
      return null
    }
  },
  set: (status) => set({ status }),
}))

/** Whether `path` is on a server reached with ssh, whose ids start with `s` (servers.rs). */
export const isServerPath = (path: string | null | undefined): path is string => !!parseRemotePath(path ?? '')?.id.startsWith('s')

const OFFLINE = '__WRITAN_OFFLINE__'

/** Whether a file command failed because its server can't be reached, not because of the file. */
export const isOffline = (err: unknown) => String((err as Error)?.message ?? err).includes(OFFLINE)

export function machineName(id: string): string {
  return useRemote.getState().status?.machines.find((m) => m.id === id)?.name ?? id
}

/** A path as the person reads it: `bbb: ~/reports/a.md` for one on another computer. */
export function displayPath(path: string): string {
  const remote = parseRemotePath(path)
  if (!remote) return tildify(path)
  return `${machineName(remote.id)}: ${tildify(remote.path)}`
}

/** A path to paste elsewhere: `bbb:/home/eli/reports/a.md` for one on another computer, like scp. */
export function copyablePath(path: string): string {
  const remote = parseRemotePath(path)
  return remote ? `${machineName(remote.id)}:${remote.path}` : path
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<T>(cmd, args)
}

const setStatus = (status: RemoteStatus) => {
  useRemote.getState().set(status)
  return status
}

export const setSharedFolders = (folders: string[]) => call<RemoteStatus>('remote_set_folders', { folders }).then(setStatus)
export const shareAllFolders = (all: boolean) => call<RemoteStatus>('remote_share_all', { all }).then(setStatus)
export const setComputerName = (name: string) => call<RemoteStatus>('remote_set_name', { name }).then(setStatus)
export const forgetMachine = (id: string) => call<RemoteStatus>('remote_forget', { id }).then(setStatus)
export const machineFolders = (id: string) => call<RemoteFolder[]>('remote_folders', { id })

export interface RemoteDocument {
  path: string
  /** 0 when that computer's Writan is too old to say. */
  modifiedMs: number
}

/** The documents under `root` someone may want to read: the ones in folders of software are left out (`documents_sync`). */
export const remoteDocuments = (root: string, extensions: string[]) => call<RemoteDocument[]>('remote_documents', { root, extensions, limit: 5000 })
/** Fails when that computer stopped waiting, or when another one is being added with the code. */
export const answerPairing = (request: string, allow: boolean) => call<void>('remote_pair_answer', { request, allow })

let pairings = 0
/** An id for a code shown or entered. Not only a count, which would start again when the page reloads. */
const pairingId = () => `${Date.now()}-${++pairings}`

/** One attempt at entering a code. */
export interface EnteredCode {
  /** The computer, once it's added. */
  machine: Promise<Machine>
  /** The person says that the words are on the other computer too. */
  agree: () => void
  /** Ends it, unless the other computer has allowed it by now. */
  cancel: () => void
}

/** Adds the computer showing `code`. `onWords` gets the two words it shows too. Then it waits for `agree` here and for the person there. */
export function joinPairing(code: string, onWords: (words: string) => void): EnteredCode {
  const attempt = pairingId()
  const tell = (cmd: string) => () => void call<void>(cmd, { attempt }).catch(() => {})
  return { machine: enterCode(attempt, code, onWords), agree: tell('remote_pair_agree'), cancel: tell('remote_pair_cancel') }
}

async function enterCode(attempt: string, code: string, onWords: (words: string) => void): Promise<Machine> {
  const { Channel } = await import('@tauri-apps/api/core')
  const events = new Channel<{ type: 'words'; words: string }>((e) => onWords(e.words))
  const machine = await call<Machine>('remote_pair_join', { attempt, code, events })
  await useRemote.getState().load()
  return machine
}

/**
 * Shows a code that lets another computer open this one's files. `onEvent` hears who asks and who paired.
 * `stop` ends it, also while the code is still being made.
 */
export function showPairing(onEvent: (e: PairEvent) => void): { code: Promise<string>; stop: () => void } {
  const showing = pairingId()
  return { code: showCode(showing, onEvent), stop: () => void call<void>('remote_pair_stop', { showing }).catch(() => {}) }
}

async function showCode(showing: string, onEvent: (e: PairEvent) => void): Promise<string> {
  const { Channel } = await import('@tauri-apps/api/core')
  const events = new Channel<PairEvent>((e) => {
    if (e.type === 'paired') void useRemote.getState().load()
    onEvent(e)
  })
  const { code } = await call<{ code: string }>('remote_pair_show', { showing, events })
  return code
}

/**
 * Loads the servers and who's paired, and lets agents on those computers into documents opened from them
 * (collab/agents/bridge.ts) while there's one and Settings › AI agents lets agents in. Returns the undo.
 */
export function startRemote(): () => void {
  if (!isTauri) return () => {}
  let bridge: Promise<{ refresh(): void; stop(): void }> | null = null
  let known = 0
  const stop = () => {
    void bridge?.then((b) => b.stop())
    bridge = null
  }
  const follow = () => {
    const count = useRemote.getState().status?.machines.length ?? 0
    const more = count > known
    known = count
    if (!count || !useAi.getState().agents) stop()
    else if (!bridge) bridge = import('../collab/agents/bridge').then((m) => m.startRemoteBridge())
    // A new server or paired computer: reach it too.
    else if (more) void bridge.then((b) => b.refresh())
  }
  // A page that was reloaded just as agents were turned off may have left its bridges open.
  if (!useAi.getState().agents) void call('remote_bridge_machines', { machines: [] }).catch(() => {})
  const unsubscribe = [useRemote.subscribe(follow), useAi.subscribe(follow)]
  void useRemote.getState().load()
  return () => {
    for (const f of unsubscribe) f()
    stop()
  }
}
