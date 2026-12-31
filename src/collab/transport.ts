// How a shared document reaches the relay that orders everyone's changes.
//
// In the app the relay runs in Rust (src-tauri/src/collab): sharing starts it on this computer,
// and every connection, the sharer's own included, goes through Rust, since the page's content
// security policy doesn't allow sockets to other machines. Guests reach the sharer's relay through
// an encrypted iroh connection between the two apps (src-tauri/src/collab/p2p.rs), found through
// the code directory or, without the internet, on the local network. In a plain browser (development and the browser tests) the
// page talks WebSocket to a relay itself, the standalone one in src-tauri/relay,
// which creates a session for whoever shares first. A relay in the cloud would be reached the same
// way.

import { bytesToBase64Url } from '../lib/base64'
import { isTauri, isWeb } from '../lib/platform'
import { browserRelay, connect, native, type Transport, type TransportEvents } from './connect'
import { resetNative, type JoinRequest } from './state'
import { BUILD, checkVersion } from './version'

export { browserRelay, connect, resetNative, type JoinRequest, type Transport, type TransportEvents }

/** A session someone can join: the relay's address and the secret that lets them in. */
export interface Invite {
  /** `ws://host:port/v1/<session>`, without the token, or `writan-p2p://…` from a code. */
  url: string
  /** Empty for `writan-p2p://`, whose token comes once the sharer lets this copy in. */
  token: string
  p2p?: boolean
  /** For `writan-p2p://`: what this person's agents join with instead of the code (p2p.rs). */
  seat?: string
}

/** How people join a shared document. */
export interface Published {
  invite: string
  /** Six digits guests join with instead of the link: anywhere when `internet`, else on the network. Either way they wait to be let in. None in a browser. */
  code: string | null
  /** This computer's addresses on the network, for showing. */
  addresses: string[]
  /** Whether the code is in the directory, for guests anywhere. It works until sharing stops. */
  internet: boolean
  /** Why sharing over the internet didn't start, when it didn't. */
  internetError: string | null
}

/** What sharing a document gives: the sharer's own way in, and how others join unless only this
 * computer's agents can (`published` is null). */
export interface Hosting {
  session: string
  local: Invite
  hostKey: string
  published: Published | null
}

const P2P = 'writan-p2p://'

/** Reads an invite link (`ws://192.168.1.20:47811/v1/abc?token=…`). */
export function parseInvite(text: string): Invite | null {
  try {
    const url = new URL(text.trim())
    if (url.protocol !== 'ws:' && url.protocol !== 'wss:') return null
    const token = url.searchParams.get('token')
    if (!token || !/^\/v1\/[A-Za-z0-9_-]+$/.test(url.pathname)) return null
    url.search = ''
    url.hash = ''
    return { url: url.toString(), token }
  } catch {
    return null
  }
}

/** The six digits in what someone typed (`482 913`, `482-913`), or null if it isn't a code. */
export function parseCode(text: string): string | null {
  const digits = text.replace(/[\s-]/g, '')
  return /^\d{6}$/.test(digits) ? digits : null
}

/**
 * Finds who is sharing with `code` and returns their invite, with the link to show for it: from the
 * code directory, or else from the computers nearby (src-tauri/src/collab/mod.rs, `collab_find`).
 */
export async function findInvite(code: string): Promise<{ invite: Invite; link: string | null }> {
  const found = await lookUp(code)
  // Before the person sharing is asked to let this copy in, which couldn't edit with them.
  if (found.invite.p2p) await checkVersion(found.invite.url.slice(P2P.length), code)
  return found
}

async function lookUp(code: string): Promise<{ invite: Invite; link: string | null }> {
  // The web build looks the code up itself and joins with the same invite (webJoin.ts).
  if (isWeb) return { invite: { url: await (await import('./webJoin')).findWeb(code), token: '', p2p: true }, link: null }
  if (!isTauri) throw new Error('In the browser, join with the link instead of a code.')
  const { invoke } = await import('@tauri-apps/api/core')
  const found = await invoke<string>('collab_find', { code })
  // From the directory or the network: only Rust reads it, and there's no link to show for it.
  if (found.startsWith(P2P)) return { invite: { url: found, token: '', p2p: true }, link: null }
  const invite = parseInvite(found)
  if (!invite) throw new Error('The computer sharing sent a link Writan can’t read.')
  return { invite, link: found }
}

function randomId(bytes: number) {
  const b = crypto.getRandomValues(new Uint8Array(bytes))
  return bytesToBase64Url(b)
}

type PublishedInfo = { addresses: string[]; inviteUrl: string; code: string; internet: boolean; internetError: string | null }

function published(info: PublishedInfo): Published {
  return {
    invite: info.inviteUrl,
    code: info.code,
    addresses: info.addresses,
    internet: info.internet,
    internetError: info.internetError,
  }
}

/** In a browser, how people join through the relay. */
function browserPublished(local: Invite): Published {
  return { invite: `${local.url}?token=${local.token}`, code: null, addresses: [], internet: false, internetError: null }
}

/**
 * Starts hosting a session for a document. In the app, every guest waits to be let in.
 * A `private` session has no code: only this computer's agents join it, until `publish` gives it
 * one.
 */
export async function host(name: string, kind: string, isPrivate = false): Promise<Hosting> {
  await resetNative()
  if (isTauri) {
    await listenOnce()
    const { invoke } = await import('@tauri-apps/api/core')
    type Info = Partial<PublishedInfo> & { session: string; token: string; hostKey: string; localUrl: string }
    const info = await invoke<Info>('collab_share', { name, kind, private: isPrivate, build: BUILD })
    return {
      session: info.session,
      local: { url: info.localUrl, token: info.token },
      hostKey: info.hostKey,
      published: info.inviteUrl === undefined ? null : published(info as PublishedInfo),
    }
  }
  const session = randomId(12)
  const local = { url: `${browserRelay()}/v1/${session}`, token: randomId(24) }
  return { session, local, hostKey: randomId(24), published: isPrivate ? null : browserPublished(local) }
}

/** Gives a private session (`host` with `isPrivate`) a code, so people can join it too. */
export async function publish(session: string, local: Invite): Promise<Published> {
  if (!isTauri) return browserPublished(local)
  const { invoke } = await import('@tauri-apps/api/core')
  return published(await invoke<PublishedInfo>('collab_publish', { session, token: local.token, build: BUILD }))
}

/** Ends hosting, or with `pause` until the document is opened again: the relay tells everyone. */
export async function unhost(session: string, pause = false): Promise<void> {
  if (!isTauri) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('collab_unshare', { session, pause })
}

/** A document whose sharing was paused (`GoneOn` in src-tauri/src/collab/mod.rs). */
export type GoneOn =
  | {
      /** It's shared again, and `localUrl` has the document with every change. */
      state: 'shared'
      session: string
      token: string
      hostKey: string
      localUrl: string
      name: string
      kind: string
      /** How many of the changes the document's file has; null when it isn't what Writan saved. */
      saved: number | null
      /** Whether it has ever had a file. */
      hasFile: boolean
    }
  /** Something else changed the file, so its session stays paused. */
  | { state: 'changed'; session: string }
  /** Someone else has it for this person. */
  | { state: 'moved'; session: string; at: Where }

/** Goes on sharing the document at `path`, which now has the bytes `sha` is the digest of. Null when
 * its sharing isn't paused. */
export async function resume(path: string, sha: string): Promise<GoneOn | null> {
  await resetNative()
  await listenOnce()
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<GoneOn | null>('collab_resume', { path, sha })
}

/** Where a session is that went from one computer to another (src-tauri/src/collab/turns.rs). */
export interface Where {
  turn: number
  /** An invite, whose key lets nobody in. */
  to: string
  /** Whose computer it is. */
  name?: string
  /** This person's seat there. */
  seat: string
  /** For whoever has it there, who may not know yet. */
  pass?: string
  /** The proof. When others went on without whoever had it, the last one has the list they lost first. */
  signed?: { without?: { votes?: [{ turn: number }, ...unknown[]] } | null }[]
  /** It's its owner's. Only this page's. */
  home?: boolean
}

/** How to get into a session that's on this computer (`Held` in src-tauri/src/collab/mod.rs). */
export interface Held {
  session: string
  token: string
  hostKey: string
  localUrl: string
  saved: number | null
}

/** Has this computer ready to have a session it's offered, as the relay said it, from its copy `id`. `home`: the way to
 * its owner, when that's someone else. Resolves to where this computer can be reached for it. */
export async function readyFor(id: string, offer: string, home: { invite: string; seat: string } | null): Promise<string> {
  await listenOnce()
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string>('collab_ready', { id, offer, home, build: BUILD })
}

/** Where others reach this computer for a session it's in as `client` with its copy `id`, as it could have that next. Signed. */
export async function reached(id: string, client: string): Promise<{ to: string; by: unknown }> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('collab_reached', { id, client })
}

/** An offer that never counted. */
export async function dropOffer(session: string, lock: string): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('collab_forget', { session, lock }).catch((err) => console.warn(err))
}

/** What this computer's Writan knows of where a session is, once it heard that it's `at`. When it's here, it's open.
 * `own`: it's of this person's own document, whose `file` is `[path, digest]`. */
export async function known(session: string, at: Where | null, own: boolean, file: [string, string] | null): Promise<{ here: Held } | { there: Where } | null> {
  await resetNative()
  await listenOnce()
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('collab_known', { session, at, own, file })
}

/** The session of a document in Shared with me when it's on this computer, or null. */
export async function held(id: string): Promise<Held | null> {
  await resetNative()
  await listenOnce()
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('collab_held', { id })
}

/** Keeps a copy of this person's own session, which someone else has now, to follow it there with. */
export async function followOwn(session: string, who: Record<string, string>): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('collab_follow', { session, who })
}

/** Goes on sharing a paused session's document, whatever its file is now. */
export async function resumeApart(session: string): Promise<GoneOn> {
  await resetNative()
  await listenOnce()
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<GoneOn>('collab_resume_apart', { session })
}

/** Gives an internet-shared session a new code; the old one stops working. */
export async function rotateCode(session: string): Promise<{ code: string }> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<{ code: string }>('collab_rotate_code', { session })
}

/** Removes whoever `client` is, and their agents. Resolves with the new code, or why there's none:
 * they know the old one, so that stops working either way. */
export async function removeClient(session: string, client: string): Promise<{ code: string | null; codeError: string | null }> {
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('collab_remove', { session, client })
}

/** Lets someone waiting in, or doesn't. Fails when they've stopped waiting. */
export async function approveJoin(request: string, allow: boolean): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('collab_approve_join', { request, allow })
}

/** What the sharer's app says about guests asking to join. */
export interface HostEvents {
  joinRequest(request: JoinRequest): void
  /** There's news of where this session is (`collab-heard`). */
  heardOf(session: string): void
}

let hostEvents: HostEvents | null = null

export function onHostEvents(events: HostEvents) {
  hostEvents = events
}

let listening: Promise<void> | null = null

function listenOnce() {
  listening ??= (async () => {
    const { listen } = await import('@tauri-apps/api/event')
    await listen<JoinRequest>('collab-join-request', (e) => hostEvents?.joinRequest(e.payload))
    await listen<string>('collab-heard', (e) => hostEvents?.heardOf(e.payload))
  })()
  return listening
}

/** What a copy that was let in before joins with: its person's seat. `attended`: a person waits for it and can give up (`cancelJoins`). */
export interface Back {
  seat: string
  agent?: string
  resume?: boolean
  attended?: boolean
}

/**
 * Joins a session found with a code (`writan-p2p://…`) as `name`. Resolves once the sharer
 * has let this copy in, with the token for the hello and, for a person, the seat their agents join
 * with. An agent joins with its person's seat (`as`), and closing the Join dialog doesn't give it
 * up. In the app, `keep` has what it hears kept on this computer (`Who` in src-tauri/src/collab/guests.rs).
 */
export async function connectP2p(url: string, name: string, events: TransportEvents, as?: Back, keep?: Record<string, string>, at?: Where): Promise<{ transport: Transport; token: string; seat: string }> {
  // Numbered before anything waits, so `cancelJoins` covers it from the start, even when Rust
  // hears the cancel first.
  const attempt = as && !as.attended ? null : ++joinAttempts
  if (isWeb) return (await import('./webJoin')).connectWeb(url, name, events, as, at)
  await resetNative()
  const { invoke } = await import('@tauri-apps/api/core')
  let joined: { token: string; seat: string } | undefined
  const { transport } = await native(async (channel) => {
    const info = await invoke<{ conn: number; token: string; seat: string }>('collab_connect_p2p', { url, name, attempt, seat: as?.seat ?? null, agent: as?.agent ?? null, resume: as?.resume ?? false, engine: BUILD.engine, at: at ?? null, keep: keep ?? null, events: channel })
    joined = info
    return info.conn
  }, events)
  return { transport, token: joined!.token, seat: joined!.seat }
}

let joinAttempts = 0

/** Gives up the joins started so far (the Join dialog closed). */
export function cancelJoins() {
  const upTo = joinAttempts
  // After the reset the joins wait for too, which would forget it.
  if (isTauri) void resetNative().then(() => import('@tauri-apps/api/core')).then(({ invoke }) => invoke('collab_cancel_joins', { upTo }).catch(() => {}))
}
