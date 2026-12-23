// Generic idle-terminating, abort- and timeout-aware RPC client for module Web Workers.

export type DistributiveOmit<T, K extends keyof T> = T extends unknown ? Omit<T, K> : never

/** Returns a fresh transferable copy of `bytes`. */
export function toTransferCopy(bytes: Uint8Array): Uint8Array {
  return bytes.slice()
}

/** Returns `bytes` as-is when it already owns its full ArrayBuffer, otherwise a fresh copy. */
export function toTransferOwned(bytes: Uint8Array): Uint8Array {
  return bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength && bytes.buffer instanceof ArrayBuffer
    ? bytes
    : bytes.slice()
}

export interface WorkerRpcOptions<Res extends { id: number }> {
  create: () => Worker
  idleMs?: number
  timeoutMs?: number
  errorMessage: string
  unreadableMessage?: string
  /** Extracts an error message if `res` represents an error reply. */
  getError: (res: Res) => string | undefined
}

export interface WorkerRpcClient<Req extends { id: number }, Res extends { id: number }> {
  call(request: DistributiveOmit<Req, 'id'>, transfers?: Transferable[], signal?: AbortSignal): Promise<Res>
  /** Starts the worker ahead of a call that's sure to come soon. It ends as any other does if none does. */
  start(): void
  dispose(reason?: unknown): void
}

export function createWorkerRpc<Req extends { id: number }, Res extends { id: number }>(
  opts: WorkerRpcOptions<Res>,
): WorkerRpcClient<Req, Res> {
  const idleMs = opts.idleMs ?? 30_000
  let worker: Worker | undefined
  let idleTimer: ReturnType<typeof setTimeout> | undefined
  let nextId = 0
  const pending = new Map<
    number,
    { resolve: (res: Res) => void; reject: (err: unknown) => void; cleanup: () => void }
  >()

  const failAll = (err: unknown) => {
    for (const entry of pending.values()) {
      entry.cleanup()
      entry.reject(err)
    }
    pending.clear()
  }

  const stopWorker = () => {
    clearTimeout(idleTimer)
    worker?.terminate()
    worker = undefined
  }

  const scheduleIdle = () => {
    clearTimeout(idleTimer)
    if (!pending.size && worker) idleTimer = setTimeout(stopWorker, idleMs)
  }

  const ensureWorker = (): Worker => {
    clearTimeout(idleTimer)
    if (worker) return worker
    const next = opts.create()
    next.onmessage = (event: MessageEvent<Res>) => {
      const res = event.data
      const entry = pending.get(res.id)
      if (!entry) return
      pending.delete(res.id)
      entry.cleanup()
      scheduleIdle()
      const errMsg = opts.getError(res)
      if (errMsg !== undefined) entry.reject(new Error(errMsg))
      else entry.resolve(res)
    }
    next.onerror = (event) => {
      failAll(new Error(event.message || opts.errorMessage))
      stopWorker()
    }
    next.onmessageerror = () => {
      failAll(new Error(opts.unreadableMessage ?? opts.errorMessage))
      stopWorker()
    }
    worker = next
    return next
  }

  return {
    call(request, transfers = [], signal) {
      if (signal?.aborted) {
        return Promise.reject(signal.reason instanceof Error ? signal.reason : new DOMException('Cancelled', 'AbortError'))
      }
      const w = ensureWorker()
      const id = ++nextId
      return new Promise((resolve, reject) => {
        let timer: ReturnType<typeof setTimeout> | undefined
        const cleanup = () => {
          if (timer !== undefined) clearTimeout(timer)
          signal?.removeEventListener('abort', onAbort)
        }
        const onAbort = () => {
          pending.delete(id)
          cleanup()
          if (!pending.size) stopWorker()
          reject(signal?.reason instanceof Error ? signal.reason : new DOMException('Cancelled', 'AbortError'))
        }
        if (opts.timeoutMs) {
          timer = setTimeout(() => {
            failAll(new Error(opts.errorMessage))
            stopWorker()
          }, opts.timeoutMs)
        }
        signal?.addEventListener('abort', onAbort, { once: true })
        pending.set(id, { resolve, reject, cleanup })
        try {
          w.postMessage({ ...request, id } as unknown as Req, transfers)
        } catch (err) {
          pending.delete(id)
          cleanup()
          scheduleIdle()
          reject(err)
        }
      })
    },
    start() {
      ensureWorker()
      scheduleIdle()
    },
    dispose(reason) {
      failAll(reason ?? new DOMException('Worker client disposed', 'AbortError'))
      stopWorker()
    },
  }
}
