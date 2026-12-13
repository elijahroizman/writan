interface Handler {
  postMessage(message: Record<string, unknown>): Promise<unknown>
}

const handler =
  typeof window === 'undefined'
    ? undefined
    : (window as Window & { webkit?: { messageHandlers?: { writan?: Handler } } }).webkit?.messageHandlers?.writan
export const native = import.meta.env.VITE_IOS === '1' || !!handler

export async function request<T = void>(event: string, data: Record<string, unknown> = {}): Promise<T> {
  if (!handler) throw Error('This command requires Writan on iPhone.')
  return (await handler.postMessage({ ...data, event })) as T
}

export const nativeSpelling = native
  ? {
      check: async (words: string[]) => (await request<{ words: string[] }>('check', { words })).words,
      suggest: async (word: string) => (await request<{ words: string[] }>('suggest', { word })).words,
      learn: (word: string) => request('learn', { word }),
    }
  : null

export async function pairingKey() {
  const { key } = await request<{ key: string }>('pairingKey')
  return Uint8Array.from(atob(key), (c) => c.charCodeAt(0))
}

// Native iroh owns admission and transport. The page only receives editor messages.
export async function joinNative(
  entry: string,
  name: string,
  events: import('../collab/transport').TransportEvents,
  seat?: string,
  resume = false,
) {
  const id = crypto.randomUUID()
  let done = false
  let writing = Promise.resolve()
  function close() {
    if (done) return
    done = true
    void writing.then(() => request('guestClose', { id })).catch(() => {})
  }
  function failed(reason: unknown) {
    if (!done) {
      close()
      events.closed(reason instanceof Error ? reason.message : 'Connection closed.')
    }
  }
  window.addEventListener('cancelWritanJoin', close)
  try {
    const session = await request<{ token: string; seat: string }>('joinRoom', { id, entry, name, seat: seat ?? null, resume })
    if (done) throw Error('Cancelled')
    async function read() {
      let first = true
      while (!done) {
        const frame = await request<{ text?: string; binary?: string }>('guestNext', { id, first })
        if (done) return
        first = false
        if (frame.binary) events.binary?.(new Uint8Array(await (await fetch(frame.binary)).arrayBuffer()))
        else if (frame.text != null) events.message(frame.text)
      }
    }
    void read().catch(failed)
    return {
      ...session,
      transport: {
        send(data: string | Uint8Array) {
          if (!done && typeof data === 'string') writing = writing.then(() => request<void>('guestWrite', { id, text: data })).catch(failed)
        },
        close,
      },
    }
  } finally {
    window.removeEventListener('cancelWritanJoin', close)
  }
}
