// The iPhone and iPad app's bridge to iOS (src-tauri/ios/Native/WritanNative.m), for what the
// web view can't do itself. Each call answers through a promise. The native side adds the
// bridge a moment after launch, so calls wait briefly for it before giving up.
import { isIOS } from '../lib/platform'

interface Handler {
  postMessage(body: unknown): Promise<unknown>
}

const handler = () => (window as { webkit?: { messageHandlers?: { writan?: Handler } } }).webkit?.messageHandlers?.writan

/** Whether this is the iOS app, which has the bridge (or soon will). */
export const hasNative = () => isIOS && !!(window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__

/** Calls the native side, waiting up to five seconds for the bridge. */
export async function native<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  for (let waited = 0; !handler(); waited += 100) {
    if (!hasNative() || waited >= 5000) throw new Error('This device has no native bridge.')
    await new Promise((r) => setTimeout(r, 100))
  }
  return (await handler()!.postMessage({ cmd, ...args })) as T
}

/**
 * Turns an iPhone sideways ('landscape', for a presentation) or lets it follow the phone again
 * ('auto'). iPads and the browser ignore it.
 */
export function setOrientation(value: 'landscape' | 'auto') {
  if (hasNative()) void native('orientation', { value }).catch(() => {})
}
