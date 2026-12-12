// Joining over the internet from Writan's web build (docs/internals/web.md). The app does this in
// Rust (src-tauri/src/collab/p2p.rs); a browser does the same with that code's guest half compiled
// to WebAssembly (crates/collab-wasm): it looks the code up in the code directory, dials the
// host's iroh endpoint through n0's relays and asks to be let in, so the host needs nothing new.

import type { Transport, TransportEvents } from './transport'

/** The code directory (`DEFAULT_URL` in src-tauri/src/collab/directory.rs). */
const DIRECTORY = ((import.meta.env.VITE_WRITAN_JOIN_URL as string | undefined) ?? 'https://writan-join.floral-bird-5f7a.workers.dev').replace(/\/+$/, '')

const P2P = 'writan-p2p://'

function toBase64Url(text: string) {
  const bytes = new TextEncoder().encode(text)
  let binary = ''
  for (const b of bytes) binary += String.fromCharCode(b)
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
}

function fromBase64Url(text: string) {
  const binary = atob(text.replace(/-/g, '+').replace(/_/g, '/'))
  return new TextDecoder().decode(Uint8Array.from(binary, (c) => c.charCodeAt(0)))
}

/** The `writan-p2p://` invite for `code`, from the directory, as the app's `collab_find` gives it. */
export async function findWeb(code: string): Promise<string> {
  return P2P + toBase64Url(await lookupCode(code))
}

export async function lookupCode(code: string): Promise<string> {
  const unreachable = 'Couldn’t reach Writan’s code directory. Check your connection and try again.'
  // As long as the app gives it (TIMEOUT in src-tauri/src/collab/directory.rs), body included.
  // A timer, not AbortSignal.timeout, which Safari 15 doesn't have.
  const abort = new AbortController()
  const timer = setTimeout(() => abort.abort(), 8000)
  try {
    const url = `${DIRECTORY}/rooms/${code}`
    const res = await (async () => {
      if (import.meta.env.VITE_MOBILE === '1') {
        const { native, request } = await import('../mobile/device')
        if (native) {
          const { status, body } = await request<{ status: number; body: string }>('lookup', { code })
          return new Response(body, { status })
        }
      }
      return fetch(url, { cache: 'no-store', signal: abort.signal })
    })().catch(() => null)
    if (!res) throw new Error(unreachable)
    if (res.status === 404) throw new Error('Nobody is sharing with that link any more. Ask for a new one.')
    if (res.status === 429) throw new Error('Too many tries. Wait a minute and try again.')
    if (!res.ok) throw new Error('Writan’s code directory didn’t answer. Try again in a moment.')
    const body = (await res.json().catch(() => null)) as { endpointAddr?: unknown } | null
    if (!body?.endpointAddr) throw new Error(unreachable)
    return JSON.stringify(body.endpointAddr)
  } finally {
    clearTimeout(timer)
  }
}

type Wasm = typeof import('virtual:collab-wasm')
let wasm: Promise<Wasm> | null = null

export function loadGuestEngine(): Promise<Wasm> {
  wasm ??= import('virtual:collab-wasm')
    .then(async (m) => {
      await m.default()
      return m
    })
    .catch((err: unknown) => {
      // Not kept, so Try again loads it again.
      wasm = null
      throw err
    })
  return wasm
}

/** Called while the person sharing is asked to let this copy in. */
const waitingListeners = new Set<() => void>()

/** Calls `f` each time a join from this page starts waiting for the person sharing. Returns the undo. */
export function onWebWaiting(f: () => void): () => void {
  waitingListeners.add(f)
  return () => void waitingListeners.delete(f)
}

/** Joins the `writan-p2p://` invite `url` as `name`, once the person sharing lets this copy in. A reconnect uses the seat it already had (`as.resume`), which needs no new approval. */
export async function connectWeb(url: string, name: string, events: TransportEvents, as?: { seat: string; agent?: string; resume?: boolean }): Promise<{ transport: Transport; token: string; seat: string }> {
  if (!url.startsWith(P2P)) throw new Error('That isn’t an internet invite.')
  const entry = fromBase64Url(url.slice(P2P.length))
  if (import.meta.env.VITE_MOBILE === '1') {
    const { native, joinNative } = await import('../mobile/device')
    if (native) {
      waitingListeners.forEach((f) => f())
      return joinNative(entry, name, events, as?.seat, as?.resume)
    }
  }
  const m = await loadGuestEngine()
  let done = false
  const guest = await m.join(
    entry,
    name,
    as?.seat ?? null,
    as?.resume ?? false,
    () => waitingListeners.forEach((f) => f()),
    (frame: string | Uint8Array) => {
      if (done) return
      if (typeof frame === 'string') events.message(frame)
      else events.binary?.(frame)
    },
    (reason: string) => {
      if (done) return
      done = true
      events.closed(reason)
    },
  )
  return {
    token: guest.token,
    seat: guest.seat,
    transport: {
      send: (data) => {
        if (typeof data !== 'string') return
        if (!guest.send(data) && !done) {
          done = true
          events.closed('closed')
        }
      },
      close: () => {
        done = true
        guest.close()
      },
    },
  }
}
