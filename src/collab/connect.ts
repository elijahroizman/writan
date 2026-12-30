// Low-level relay connection shared by collab/transport.ts and collab/agents/bridge.ts, so the
// MCP agent bridge doesn't pull hosting, code directory lookup, or P2P join code on startup.

import { isTauri } from '../lib/platform'
import { resetNative } from './state'

export interface Transport {
  send(data: string | Uint8Array): void
  close(): void
}

export interface TransportEvents {
  message(data: string): void
  binary?(data: Uint8Array): void
  closed(reason: string): void
  /** Joining with a code: the person sharing is asked now. */
  waiting?(): void
}

/** Leading magic byte for binary snapshot envelopes (`BINARY_MAGIC` in relay.rs). */
export const BINARY_MAGIC = 0x01

/** The relay a browser shares through. */
export function browserRelay(): string {
  try {
    const stored = localStorage.getItem('workspace.collabRelay')
    if (stored) return stored.replace(/\/+$/, '')
  } catch {
    // Storage can be off; the default relay is fine.
  }
  return (import.meta.env.VITE_COLLAB_RELAY as string | undefined) ?? 'ws://127.0.0.1:47812'
}

/** What a connection's channel carries: `{ waiting }` first when joining with a code, each message as UTF-8 bytes, then `{ closed }` once. */
type Frame = ArrayBuffer | ArrayBufferView | number[] | { waiting: true } | { closed: string }

const utf8 = new TextDecoder()
const toUtf8 = new TextEncoder()

/**
 * A connection Rust holds. `open` starts it with a channel for what arrives, and returns its id.
 * Messages come on a channel, not as events: an event is a script the web view runs with the
 * message inside, which takes seconds for a picture of a few megabytes, and a channel fetches
 * big ones as bytes instead. A channel also keeps them in order with the close.
 */
export async function native(open: (channel: unknown) => Promise<number>, events: TransportEvents): Promise<{ conn: number; transport: Transport }> {
  const { Channel, invoke } = await import('@tauri-apps/api/core')
  let done = false
  const end = (reason: string) => {
    if (done) return
    done = true
    events.closed(reason)
  }
  const channel = new Channel<Frame>((frame) => {
    if (done) return
    let bytes: Uint8Array
    if (frame instanceof ArrayBuffer) bytes = new Uint8Array(frame)
    else if (ArrayBuffer.isView(frame)) bytes = new Uint8Array(frame.buffer, frame.byteOffset, frame.byteLength)
    else if (Array.isArray(frame)) bytes = new Uint8Array(frame)
    else if ('waiting' in frame) return events.waiting?.()
    else return end(frame.closed)
    if (bytes[0] === BINARY_MAGIC) events.binary?.(bytes)
    else events.message(utf8.decode(bytes))
  })
  const conn = await open(channel)
  const fail = (err: unknown) => {
    if (done) return
    void invoke('collab_close', { conn }).catch(() => {})
    end(String((err as Error)?.message ?? err))
  }
  return {
    conn,
    transport: {
      // As bytes, so a big change or binary snapshot isn't escaped into JSON here and read back out in Rust.
      send: (data) => {
        const body = typeof data === 'string' ? toUtf8.encode(data) : data
        void invoke('collab_send', body, { headers: { 'x-conn': String(conn) } }).catch(fail)
      },
      close: () => {
        done = true
        void invoke('collab_close', { conn }).catch(() => {})
      },
    },
  }
}

/** Opens a connection to a relay. `keep`: which copy on this computer keeps what it hears. */
export async function connect(url: string, events: TransportEvents, keep?: Record<string, string>): Promise<Transport> {
  await resetNative()
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core')
    return (await native((channel) => invoke<number>('collab_connect', { url, keep: keep ?? null, events: channel }), events)).transport
  }
  const ws = new WebSocket(url)
  ws.binaryType = 'arraybuffer'
  await new Promise<void>((resolve, reject) => {
    ws.onopen = () => resolve()
    ws.onerror = () => reject(new Error(`Couldn’t reach ${new URL(url).host}.`))
  })
  let done = false
  ws.onmessage = (e) => {
    if (typeof e.data === 'string') events.message(e.data)
    else if (e.data instanceof ArrayBuffer) events.binary?.(new Uint8Array(e.data))
  }
  ws.onclose = (e) => {
    if (done) return
    done = true
    events.closed(e.reason || 'closed')
  }
  return {
    send: (data) => ws.readyState === WebSocket.OPEN && ws.send(typeof data === 'string' ? data : (data as Uint8Array<ArrayBuffer>)),
    close: () => {
      done = true
      // A close frame must not pass text already sent (the host's `end`, most importantly):
      // the browser drops what is still buffered when close is called right behind it.
      const close = () => ws.close()
      if (ws.bufferedAmount === 0) return close()
      let waited = 0
      const timer = window.setInterval(() => {
        waited += 10
        if (ws.bufferedAmount === 0 || waited >= 1_000) {
          window.clearInterval(timer)
          close()
        }
      }, 10)
    },
  }
}
