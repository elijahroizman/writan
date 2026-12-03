// The iPhone and iPad app's bridge to iOS (src-tauri/ios/Native/WritanNative.m), for what the
// web view can't do itself. Each call answers through a promise. The native side adds the
// bridge a moment after launch, so calls wait briefly for it before giving up.
import { isIOS } from '../lib/platform'
import { useViewerState } from '../plugins/viewerState'
import { useWorkspace } from '../state/workspace'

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

/** Base64 for the bridge, in chunks so a large document doesn't overflow the call stack. */
function base64(bytes: Uint8Array): string {
  let out = ''
  for (let i = 0; i < bytes.length; i += 0x8000) out += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(out)
}

/**
 * The system share sheet (AirDrop, Messages, Mail, Save to Files, Print…) for a document's bytes,
 * named `name`. Resolves whether it was sent somewhere; rejects without the bridge.
 */
export function shareFile(name: string, bytes: Uint8Array): Promise<boolean> {
  return native<boolean>('share', { name, data: base64(bytes) })
}

export interface AlertButton {
  label: string
  style?: 'default' | 'cancel' | 'destructive'
  /** The one in bold, the answer Return would give. */
  preferred?: boolean
}

/** One of the app's questions as an iOS alert. Resolves the index of the button tapped. */
export function nativeAlert(title: string, message: string | undefined, buttons: AlertButton[]): Promise<number> {
  return native<number>('alert', { title, message, buttons })
}

/**
 * Hides iOS's status bar while a picture is shown on its own (its bars tapped away), as Photos
 * does, and brings it back for everything else.
 */
export function setStatusBarHidden(hidden: boolean) {
  if (hasNative()) void native('statusBar', { hidden }).catch(() => {})
}

// The picture in front with its bars put away: the status bar goes too.
if (hasNative()) {
  let hidden = false
  const update = () => {
    const tabId = useWorkspace.getState().activeId
    const next = !!useViewerState.getState()[tabId]?.chromeHidden
    if (next !== hidden) setStatusBarHidden((hidden = next))
  }
  useWorkspace.subscribe(update)
  useViewerState.subscribe(update)
}
