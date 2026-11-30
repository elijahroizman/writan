// Where Writan runs, and what it can do there. Code outside src/platform and src/lib/platform.ts
// asks `can.*` ("can it show a file in its folder?"), never which shell it is in, so a new shell
// (an iPad or phone app, a full web app) is a new row in `capabilities` plus its services, not
// edits all over the app. docs/internals/platforms.md walks through adding one.

/**
 * - `desktop`: the Tauri app on macOS, Windows or Linux.
 * - `mobile`: the same Tauri app on iOS, iPadOS or Android (not shipped yet; see platforms.md).
 * - `web`: the web build for guests of a shared document (`npm run build:web`).
 * - `browser`: the development build in a plain browser (`npm run dev`, the browser tests).
 */
export type PlatformKind = 'desktop' | 'mobile' | 'web' | 'browser'
export type Os = 'mac' | 'windows' | 'linux' | 'ios' | 'android' | 'other'

/** The web build, known when it's built, so its code splits from the app's. */
export const isWebBuild = import.meta.env.VITE_WEB === '1'

const nav = typeof navigator !== 'undefined' ? navigator : undefined
const platformName = nav ? nav.platform || nav.userAgent : ''
const agent = nav?.userAgent ?? ''

function detectOs(): Os {
  if (/Android/.test(agent)) return 'android'
  // iPadOS says it's a Mac; a touch screen gives it away.
  if (/iPhone|iPad|iPod/.test(agent) || (/Mac/.test(platformName) && (nav?.maxTouchPoints ?? 0) > 1)) return 'ios'
  if (/Mac/.test(platformName)) return 'mac'
  if (/Win/.test(platformName)) return 'windows'
  if (/Linux/.test(platformName)) return 'linux'
  return 'other'
}

export const os: Os = detectOs()

/** Inside the Tauri shell, whose Rust side answers `native.invoke`. */
const hasNative = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

export const kind: PlatformKind = hasNative ? (os === 'ios' || os === 'android' ? 'mobile' : 'desktop') : isWebBuild ? 'web' : 'browser'

/** A finger is the main pointer: bigger targets, no hover. */
export const touch = typeof matchMedia !== 'undefined' && matchMedia('(pointer: coarse)').matches

export interface Capabilities {
  /** Documents are files that save in place, autosave, reload from disk and keep a version history. Elsewhere, saving downloads a copy. */
  files: boolean
  /** Folders open in the sidebar (a folder picker; the mobile dialog has none). */
  folders: boolean
  /** ⌘O's one panel for documents or a folder (src-tauri/src/open_dialog.rs). Elsewhere Open picks files. */
  openPanel: boolean
  /** Show a file in Finder or File Explorer. */
  reveal: boolean
  /** A native menu bar carries the app's commands and their shortcuts (macOS and Windows). */
  menuBar: boolean
  /**
   * The window's controls: macOS's traffic lights and Windows' caption buttons, which the title
   * bar makes room for, or Linux's, which the tab strip draws itself with its menus.
   */
  windowChrome: 'mac' | 'windows' | 'linux' | null
  /** Check for a new version. */
  updates: boolean
  /** Install it in place (not on Linux, where the package manager does). */
  installUpdates: boolean
  /** Change the app's own icon. */
  appIcon: boolean
  /** Compile LaTeX with the system's TeX. */
  tex: boolean
  /** Run the MCP server and set up AI agents (Claude Code, Codex…). */
  agents: boolean
  /** The `writan` shell command (a Mac). */
  cli: boolean
  /** Become the default app for its file types. */
  defaultApp: boolean
  /** The system's spell checker. */
  systemSpelling: boolean
  /** Download optional plugins (LaTeX) rather than load them from the build. */
  downloadPlugins: boolean
  /** A themes folder on disk that other apps and agents can write to. */
  themesFolder: boolean
  /**
   * Sharing a document: `internet` shares with a code over the internet (iroh) and joins by code;
   * `relay` goes through a WebSocket relay (development); `guest` only joins, from a link.
   */
  sharing: 'internet' | 'relay' | 'guest'
  /** Anonymous usage events (when the person agrees). */
  analytics: boolean
}

/** What each kind of shell can do. A new shell starts here. */
export function capabilities(kind: PlatformKind, os: Os): Capabilities {
  const desktop = kind === 'desktop'
  const native = desktop || kind === 'mobile'
  return {
    files: native,
    folders: desktop,
    openPanel: desktop,
    reveal: desktop,
    menuBar: desktop && (os === 'mac' || os === 'windows'),
    windowChrome: !desktop ? null : os === 'mac' || os === 'windows' || os === 'linux' ? os : null,
    updates: desktop && !import.meta.env.DEV,
    installUpdates: desktop && !import.meta.env.DEV && os !== 'linux',
    appIcon: desktop,
    tex: desktop,
    agents: desktop,
    cli: desktop && os === 'mac',
    defaultApp: desktop && (os === 'mac' || os === 'windows' || os === 'linux'),
    // The Rust side checks spelling on macOS, Windows and Linux only.
    systemSpelling: desktop,
    downloadPlugins: desktop && !import.meta.env.DEV,
    themesFolder: desktop,
    sharing: native ? 'internet' : kind === 'web' ? 'guest' : 'relay',
    analytics: native || kind === 'web',
  }
}

export const can: Capabilities = capabilities(kind, os)

type Unlisten = () => void

/**
 * The one way to the shell's Rust side (src-tauri). Nothing else imports `@tauri-apps/api/core`
 * or its events: a shell without Rust leaves `available` false and answers here.
 */
export const native = {
  available: hasNative,
  async invoke<T>(cmd: string, args?: Record<string, unknown> | Uint8Array, options?: { headers: Record<string, string> }): Promise<T> {
    if (!hasNative) throw new Error(`${cmd} needs the desktop app`)
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke<T>(cmd, args, options)
  },
  /** A channel the Rust side streams messages back on, in order (a command's `events` argument). */
  async channel<T>(onMessage: (message: T) => void): Promise<unknown> {
    const { Channel } = await import('@tauri-apps/api/core')
    return new Channel<T>(onMessage)
  },
  /** Hears an event from the Rust side. Does nothing without one. */
  async listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten> {
    if (!hasNative) return () => {}
    const { listen } = await import('@tauri-apps/api/event')
    return listen<T>(event, (e) => handler(e.payload))
  },
}
