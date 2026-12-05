// Low-level relay connection shared by collab/transport.ts and collab/agents/bridge.ts, so the
// MCP agent bridge doesn't pull hosting, code directory lookup, or P2P join code on startup.

import { isTauri } from '../lib/platform'
import { resetNative } from './state'

export interface Transport {
  send(data: string): void
  close(): void
}

export interface TransportEvents {
  message(data: string): void
  closed(reason: string): void
}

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

/** What a connection's channel carries: each message as UTF-8 bytes, then `{ closed }` once. */
type Frame = ArrayBuffer | ArrayBufferView | number[] | { closed: string }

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
    if (frame instanceof ArrayBuffer) events.message(utf8.decode(frame))
    else if (ArrayBuffer.isView(frame)) events.message(utf8.decode(frame))
    else if (Array.isArray(frame)) events.message(utf8.decode(new Uint8Array(frame)))
    else end(frame.closed)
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
      // As bytes, so a big change isn't escaped into JSON here and read back out of it in Rust.
      send: (data) => void invoke('collab_send', toUtf8.encode(data), { headers: { 'x-conn': String(conn) } }).catch(fail),
      close: () => {
        done = true
        void invoke('collab_close', { conn }).catch(() => {})
      },
    },
  }
}

/** Opens a connection to a relay. */
export async function connect(url: string, events: TransportEvents): Promise<Transport> {
  await resetNative()
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core')
    return (await native((channel) => invoke<number>('collab_connect', { url, events: channel }), events)).transport
  }
  const ws = new WebSocket(url)
  await new Promise<void>((resolve, reject) => {
    ws.onopen = () => resolve()
    ws.onerror = () => reject(new Error(`Couldn’t reach ${new URL(url).host}.`))
  })
  let done = false
  ws.onmessage = (e) => typeof e.data === 'string' && events.message(e.data)
  ws.onclose = (e) => {
    if (done) return
    done = true
    events.closed(e.reason || 'closed')
  }
  return {
    send: (data) => ws.readyState === WebSocket.OPEN && ws.send(data),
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
