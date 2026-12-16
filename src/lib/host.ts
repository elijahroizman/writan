// Optional browser host for embedded editors and integration tests. A regular
// web session uses platform.ts's browser APIs. GPUI calls Rust directly.
type Unlisten = () => void
type Listener<T> = (event: { payload: T }) => void
type Options = { headers?: Record<string, string> }
interface Host {
  invoke<T>(name: string, args?: unknown, options?: Options): Promise<T>
  listen?<T>(event: string, fn: Listener<T>): Unlisten
}

declare global {
  interface Window {
    __WRITAN_HOST__?: Host
  }
}

export async function invoke<T>(name: string, args?: unknown, options?: Options): Promise<T> {
  const host = window.__WRITAN_HOST__
  if (!host) throw new Error('This command requires a host')
  return host.invoke<T>(name, args, options)
}

export async function listen<T>(event: string, fn: Listener<T>): Promise<Unlisten> {
  return window.__WRITAN_HOST__?.listen?.(event, fn) ?? (() => {})
}

export class Channel<T> {
  constructor(public onmessage: (message: T) => void) {}
}

export const open = (options: Record<string, unknown>) => invoke<string | string[] | null>('dialog.open', { options })
export const save = (options: Record<string, unknown>) => invoke<string | null>('dialog.save', { options })
export const openUrl = (url: string) => invoke<void>('opener.open_url', { url })
export const revealItemInDir = (path: string) => invoke<void>('opener.reveal_item_in_dir', { paths: [path] })
export const relaunch = () => invoke<void>('relaunch')

type Drop = { type: 'enter' | 'over' | 'leave' } | { type: 'drop'; paths: string[] }
export const getCurrentWebview = () => ({
  onDragDropEvent: (fn: Listener<Drop>) => listen('file-drop', fn),
})
export const getCurrentWindow = () => ({
  minimize: () => invoke<void>('window.minimize'),
  toggleMaximize: () => invoke<void>('window.toggleMaximize'),
  isMaximized: () => invoke<boolean>('window.isMaximized'),
  close: () => invoke<void>('window.close'),
  destroy: () => invoke<void>('window.destroy'),
  isFullscreen: () => invoke<boolean>('window.isFullscreen'),
  setFullscreen: (on: boolean) => invoke<void>('window.setFullscreen', { on }),
  startResizeDragging: (direction: string) => invoke<void>('window.resize', { direction }),
  onResized: (fn: () => void) => listen('resize', fn),
  onCloseRequested: (fn: (event: Event) => void) => listen('close-requested', () => fn(new Event('close', { cancelable: true }))),
})

interface Release { rid: number; version: string; body?: string; date?: string }
export class Update {
  private data?: number
  constructor(private release: Release) {}
  get version() { return this.release.version }
  get body() { return this.release.body }
  get date() { return this.release.date }
  async download(_progress: undefined, options: { timeout: number }) {
    this.data = await invoke<number>('updater.download', { rid: this.release.rid, ...options })
  }
  install(options?: { restartAfterInstall: boolean }) {
    return invoke<void>('updater.install', { rid: this.release.rid, data: this.data, ...options })
  }
  close() { return invoke<void>('updater.close', { rid: this.release.rid, data: this.data }) }
}
