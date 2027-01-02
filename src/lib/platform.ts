// Thin wrapper over the native shell. Inside the Tauri app everything goes to
// Rust; in a plain browser (`npm run dev` without Tauri) it falls back to file
// pickers and downloads so the UI can still be developed and tested.

import type { DocKind } from './kinds'
import { KINDS, kindFromPath } from './kinds'
import { showDialog } from './dialogs'
import { asFileType } from './officeTypes'
import { copyKeptOut } from '../state/keptOut'
import { PICTURE_EXTENSIONS, PICTURE_MIME, type PictureFormat } from './images/formats'

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
/** The web build for guests of a shared document (`npm run build:web`), opened from a link. */
export const isWeb = import.meta.env.VITE_WEB === '1'
/**
 * Writan Dev, a copy built from a branch to try beside the real one (.github/workflows/dev-app.yml).
 * A changed interface isn't built knowing that, so the app says so (src-tauri/src/window_state.rs).
 */
export const isDevCopy = import.meta.env.VITE_DEV_COPY === '1' || (typeof window !== 'undefined' && (window as { __writanDevCopy?: boolean }).__writanDevCopy === true)
/** What to type in a terminal to run this copy (COMMAND in src-tauri/src/identity.rs). */
export const COMMAND = isDevCopy ? 'writan-dev' : 'writan'
export const isMac = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform || navigator.userAgent)
export const isWindows = typeof navigator !== 'undefined' && /Win/.test(navigator.platform || navigator.userAgent)
export const isLinux = typeof navigator !== 'undefined' && /Linux/.test(navigator.platform || navigator.userAgent) && !/Android/.test(navigator.userAgent)
/**
 * Omarchy, where Hyprland tiles the window: no window buttons or drag area, and the layout fits
 * any tile. The app says so before the page's scripts run (`tiling_plugin` in src-tauri/src/omarchy.rs).
 */
export const isOmarchy = isTauri && isLinux && (window as { __writanOmarchy?: boolean }).__writanOmarchy === true

/** Whether the web view has the system's own thin scrollbars (src-tauri/src/window_state.rs). Elsewhere Writan draws its own (lib/scrollbars.ts). */
export const systemScrollbars = isTauri && (window as { __writanSystemScrollbars?: boolean }).__writanSystemScrollbars === true

/** “Show in Finder” on a Mac, “Show in File Explorer” on Windows. */
export const revealLabel = isMac ? 'Show in Finder' : isWindows ? 'Show in File Explorer' : 'Show in folder'

const core = () => import('@tauri-apps/api/core')
const dialog = () => import('@tauri-apps/plugin-dialog')

export interface OpenedFile {
  path: string
  name: string
  bytes: Uint8Array
}

// Browser fallback keeps picked files in memory under a fake path.
const browserFiles = new Map<string, Uint8Array>()

export function basename(path: string): string {
  return path.split(/[\\/]/).pop() || path
}

/** Shorten a path in your home folder to “~/…”. */
export function tildify(path: string): string {
  return path.replace(/^\/Users\/[^/]+/, '~').replace(/^\/home\/[^/]+/, '~').replace(/^[A-Z]:\\Users\\[^\\]+/i, '~')
}

/** Whether `path` is somewhere under the folder `base`, which has no slash at its end. */
export const isIn = (path: string, base: string) => path.startsWith(base) && /[\\/]/.test(path[base.length] ?? '')

export function dirname(path: string): string {
  const i = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'))
  return i <= 0 ? path.slice(0, i + 1) : path.slice(0, i)
}

export function joinPath(dir: string, rel: string): string {
  const sep = dir.includes('\\') && !dir.includes('/') ? '\\' : '/'
  // A folder on a network, `\\server\share`: `..` never leaves it for another server.
  const share = /^(?:remote:[^:]+:)?\\\\[^\\/]+[\\/][^\\/]+/.exec(dir)?.[0]
  if (share) return share + joinPath(dir.slice(share.length) || sep, rel).replace(/^(?![\\/])/, sep)
  const parts = (dir + sep + rel).split(/[\\/]/)
  const out: string[] = []
  for (const part of parts) {
    if (part === '..') out.pop()
    else if (part !== '.' && (part !== '' || out.length === 0)) out.push(part)
  }
  return out.join(sep)
}

/** A file's bytes. `hold`: it's opened to be edited, so its server keeps this version for the edits (lib/serverHolds.ts). */
export async function readFile(path: string, opts: { hold?: boolean } = {}): Promise<Uint8Array> {
  if (!isTauri) {
    const bytes = browserFiles.get(path)
    if (bytes) return bytes
    const res = await fetch(path)
    if (!res.ok) throw new Error(`Couldn't open “${basename(path)}”`)
    return new Uint8Array(await res.arrayBuffer())
  }
  const { invoke } = await core()
  const data = await invoke<ArrayBuffer | number[]>('read_file', opts.hold ? { path, hold: true } : { path })
  return data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data)
}

let casWriteSupported: boolean | null = null

export async function supportsCasWrite(): Promise<boolean> {
  if (!isTauri) return false
  if (casWriteSupported !== null) return casWriteSupported
  try {
    const { invoke } = await core()
    casWriteSupported = (await invoke<unknown>('write_file_supports_cas')) === true
  } catch {
    casWriteSupported = false
  }
  return casWriteSupported
}

/** The file isn't what the save expected: something else changed, moved or deleted it. Nothing was written. */
export class SaveConflict extends Error {}

/** What a write checks or keeps first. */
export interface WriteGuard {
  /** Fails with `SaveConflict` unless the file there has this digest. */
  expectedSha256?: string
  /** Puts the file that's there into its version history first, whatever the setting, and fails if it can't. */
  keepCurrent?: boolean
  /** Only as a new file. */
  noClobber?: boolean
  /** A server keeps the saved version for the edits a tab makes on it (lib/serverHolds.ts). */
  hold?: boolean
}

/**
 * Save bytes to a file. `history` also keeps this version in the file's version history, named
 * `label` if given (see src-tauri/src/history.rs). Returns the SHA-256 hex digest when saved in Tauri.
 */
export async function writeFile(
  path: string,
  bytes: Uint8Array,
  opts: WriteGuard & { history?: boolean; label?: string } = {},
): Promise<string | undefined> {
  if (!isTauri) {
    if (opts.keepCurrent) keepInBrowserHistory(path)
    if (opts.history) browserHistory(path, bytes, opts.label)
    browserFiles.set(path, bytes)
    download(basename(path), bytes)
    return undefined
  }
  const { invoke } = await core()
  const headers: Record<string, string> = { 'x-path': encodeURIComponent(path) }
  if (opts.noClobber) headers['x-no-clobber'] = '1'
  if (opts.expectedSha256) headers['x-expected-sha256'] = opts.expectedSha256
  if (opts.keepCurrent) headers['x-keep-current'] = '1'
  if (opts.hold) headers['x-hold'] = '1'
  if (opts.history) headers['x-history'] = '1'
  if (opts.history && opts.label?.trim()) headers['x-history-label'] = encodeURIComponent(opts.label.trim())
  try {
    return await invoke<string>('write_file', bytes, { headers })
  } catch (err) {
    // The code src-tauri/src/files.rs answers with, from another computer too.
    if (String(err).includes('__WRITAN_CONFLICT__')) throw new SaveConflict('The file changed since it was opened.')
    throw err
  }
}

/** Calls the file at `path` `name`, in the same folder. Its version history goes along. Fails when there's a file with that name. */
export async function renameFile(path: string, name: string): Promise<void> {
  const { invoke } = await core()
  await invoke('rename_file', { path, name })
}

// ── Version history

export interface FileVersion {
  id: string
  hash: string
  /** ms since 1970 */
  time: number
  size: number
  label?: string
  /** 'save'; 'original', the file as it was before Writan first saved over it; or 'outside', a change another app made before Writan saved over it. */
  source: string
}

// In the browser, versions live in memory for the session.
const browserVersions = new Map<string, { version: FileVersion; bytes: Uint8Array }[]>()
function browserHistory(path: string, bytes: Uint8Array, label?: string) {
  const list = browserVersions.get(path) ?? []
  const old = browserFiles.get(path)
  const time = Date.now()
  if (!list.length && old) list.unshift({ version: { id: `${time}-o`, hash: '', time: time - 1, size: old.length, source: 'original' }, bytes: old })
  list.unshift({ version: { id: `${time}-${list.length}`, hash: '', time, size: bytes.length, label: label?.trim() || undefined, source: 'save' }, bytes: bytes.slice() })
  browserVersions.set(path, list)
}

function keepInBrowserHistory(path: string) {
  const old = browserFiles.get(path)
  if (!old) return
  const list = browserVersions.get(path) ?? []
  const time = Date.now()
  browserVersions.set(path, [{ version: { id: `${time}-k${list.length}`, hash: '', time: time - 1, size: old.length, source: 'outside' }, bytes: old }, ...list])
}

/** A file's saved versions, newest first. */
export async function listVersions(path: string): Promise<FileVersion[]> {
  if (!isTauri) return (browserVersions.get(path) ?? []).map((v) => v.version)
  const { invoke } = await core()
  return invoke<FileVersion[]>('history_list', { path })
}

export async function readVersion(path: string, id: string): Promise<Uint8Array> {
  if (!isTauri) {
    const hit = browserVersions.get(path)?.find((v) => v.version.id === id)
    if (!hit) throw new Error('That version is gone.')
    return hit.bytes
  }
  const { invoke } = await core()
  const data = await invoke<ArrayBuffer | number[]>('history_read', { path, id })
  return data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data)
}

export async function labelVersion(path: string, id: string, label: string | null): Promise<void> {
  if (!isTauri) {
    const hit = browserVersions.get(path)?.find((v) => v.version.id === id)
    if (hit) hit.version.label = label?.trim() || undefined
    return
  }
  const { invoke } = await core()
  await invoke('history_label', { path, id, label })
}

export async function deleteVersion(path: string, id: string): Promise<void> {
  if (!isTauri) {
    browserVersions.set(path, (browserVersions.get(path) ?? []).filter((v) => v.version.id !== id))
    return
  }
  const { invoke } = await core()
  await invoke('history_delete', { path, id })
}

/** Bytes every file's history takes on disk. */
export async function historyUsage(): Promise<number> {
  if (!isTauri) return [...browserVersions.values()].flat().reduce((n, v) => n + v.bytes.length, 0)
  const { invoke } = await core()
  return invoke<number>('history_usage')
}

export async function clearAllHistory(): Promise<void> {
  if (!isTauri) {
    browserVersions.clear()
    return
  }
  const { invoke } = await core()
  await invoke('history_clear_all')
}

/** The clipboard's picture as PNG, on Linux, where a paste event leaves pictures out. Empty when there's none. */
export async function clipboardPicture(): Promise<Uint8Array> {
  const { invoke } = await core()
  const data = await invoke<ArrayBuffer | number[] | null>('clipboard_picture')
  return new Uint8Array(data ?? [])
}

/** The clipboard's text, for Paste in a menu. Empty when it has none, and rejects when the page isn't let read it. */
export async function clipboardText(): Promise<string> {
  // WebKitGTK never lets the page read it (src-tauri/src/clipboard.rs).
  if (!isTauri || !isLinux) return navigator.clipboard.readText()
  const { invoke } = await core()
  return (await invoke<string | null>('clipboard_text')) ?? ''
}

/** Fetch a public https resource (used for video thumbnails). */
export async function fetchBytes(url: string): Promise<Uint8Array> {
  if (!isTauri) {
    const res = await fetch(url)
    if (!res.ok) throw new Error(`Couldn't download ${url}`)
    return new Uint8Array(await res.arrayBuffer())
  }
  const { invoke } = await core()
  const data = await invoke<ArrayBuffer | number[]>('fetch_bytes', { url })
  return data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data)
}

export interface DirEntry {
  name: string
  path: string
  isDir: boolean
}

/** Test builds can fake a file system for the folder sidebar (see docs/internals/testing.md). */
type FsFake = { list(path: string): DirEntry[]; isDir(path: string): boolean }
const fsFake = () => (window as unknown as { __fsFake?: FsFake }).__fsFake

/** A folder's contents: subfolders first, then files. Hidden ones only with `hidden`. */
export async function listDir(path: string, hidden = false): Promise<DirEntry[]> {
  if (!isTauri) return fsFake()?.list(path) ?? []
  const { invoke } = await core()
  return invoke<DirEntry[]>('list_dir', { path, hidden })
}

/** Files under a folder with these extensions, up to `limit` of them. */
export async function walkDir(root: string, extensions: string[], limit = 5000): Promise<string[]> {
  if (!isTauri) {
    const fake = fsFake()
    if (!fake) return []
    const out: string[] = []
    const visit = (dir: string) => {
      for (const e of fake.list(dir)) {
        if (e.isDir) visit(e.path)
        else if (extensions.includes(e.name.split('.').pop()!.toLowerCase())) out.push(e.path)
      }
    }
    visit(root)
    return out.slice(0, limit)
  }
  const { invoke } = await core()
  return invoke<string[]>('walk_dir', { root, extensions, limit })
}

export async function isDirectory(path: string): Promise<boolean> {
  if (!isTauri) return fsFake()?.isDir(path) ?? false
  const { invoke } = await core()
  const info = await invoke<{ exists: boolean; isDir: boolean }>('path_info', { path })
  return info.exists && info.isDir
}

/** Ask for a folder. Null when cancelled. */
/** Asks for a folder. The dialog opens in `startIn`, or where the system last left it. */
export async function pickFolder(startIn?: string): Promise<string | null> {
  if (!isTauri) return fsFake() ? '/fake' : null
  const { open } = await dialog()
  const picked = await open({ directory: true, multiple: false, defaultPath: startIn })
  return typeof picked === 'string' ? picked : null
}

export async function pathExists(path: string): Promise<boolean> {
  if (!isTauri) return browserFiles.has(path) || !!fsFake()?.isDir(path)
  const { invoke } = await core()
  const info = await invoke<{ exists: boolean }>('path_info', { path })
  return info.exists
}

/** Whether two paths lead to one file on this computer, as through a link. False in the browser, and for files on another computer. */
export async function sameFile(a: string, b: string): Promise<boolean> {
  if (!isTauri) return false
  const { invoke } = await core()
  return (await invoke<boolean>('same_file', { a, b })) === true
}

/** Cheap metadata check (size + mtime) on Tauri; returns null in browser-only environments. */
export async function pathStat(path: string): Promise<{ exists: boolean; size: number; modifiedMs: number } | null> {
  if (!isTauri) return null
  const { invoke } = await core()
  const info = await invoke<{ exists: boolean; isDir: boolean; size: number; modifiedMs: number }>('path_info', { path })
  return { exists: info.exists && !info.isDir, size: info.size, modifiedMs: info.modifiedMs }
}

const ALL_EXTENSIONS = Object.values(KINDS).flatMap((k) => k.extensions)
/** What an open dialog looks for. Linux's tells capitals apart, and cameras name photos IMG_0001.JPG. */
const anyCase = (extensions: string[]) => (isLinux ? extensions.flatMap((e) => [e, e.toUpperCase()]) : extensions)

export async function pickFiles(): Promise<OpenedFile[]> {
  if (!isTauri) return pickFilesInBrowser()
  const { open } = await dialog()
  const picked = await open({
    multiple: true,
    directory: false,
    filters: [
      { name: 'Documents', extensions: anyCase(ALL_EXTENSIONS) },
      ...Object.values(KINDS).map((k) => ({ name: k.label, extensions: anyCase(k.extensions) })),
    ],
  })
  if (!picked) return []
  const paths = Array.isArray(picked) ? picked : [picked]
  return Promise.all(paths.map(async (path) => ({ path, name: basename(path), bytes: await readFile(path) })))
}

/** ⌘O: documents or a folder, from one dialog (see open_dialog.rs). Empty when cancelled. */
export async function pickPaths(): Promise<string[]> {
  const { invoke } = await core()
  return invoke<string[]>('pick_paths', { extensions: ALL_EXTENSIONS })
}

function pickFilesInBrowser(): Promise<OpenedFile[]> {
  return new Promise((resolve, reject) => {
    const input = document.createElement('input')
    input.type = 'file'
    input.multiple = true
    input.accept = ALL_EXTENSIONS.map((e) => '.' + e).join(',')
    input.onchange = async () => {
      const files = Array.from(input.files ?? [])
      try {
        resolve(await Promise.all(files.map(fileToOpened)))
      } catch (error) {
        reject(error)
      }
    }
    input.oncancel = () => resolve([])
    input.click()
  })
}

/** The pictures a picker offers, by extension (see lib/images/formats.ts). */
const IMAGE_TYPES: Record<string, string> = Object.fromEntries(
  (Object.entries(PICTURE_EXTENSIONS) as [PictureFormat, string[]][]).flatMap(([format, exts]) => exts.map((ext) => [ext, PICTURE_MIME[format]])),
)

/** Ask for pictures. Resolves to none when cancelled. */
export async function pickImages({ multiple = false } = {}): Promise<File[]> {
  if (!isTauri) {
    return new Promise((resolve) => {
      const input = document.createElement('input')
      input.type = 'file'
      input.multiple = multiple
      // Extensions as well as types: a browser doesn't know every picture's type (EMF, HEIC).
      input.accept = [...Object.keys(IMAGE_TYPES).map((ext) => `.${ext}`), ...new Set(Object.values(IMAGE_TYPES))].join(',')
      input.onchange = () => resolve(Array.from(input.files ?? []))
      input.oncancel = () => resolve([])
      input.click()
    })
  }
  const { open } = await dialog()
  const picked = await open({ multiple, directory: false, filters: [{ name: 'Images', extensions: anyCase(Object.keys(IMAGE_TYPES)) }] })
  if (!picked) return []
  return readPictures(Array.isArray(picked) ? picked : [picked])
}

/** Reads picture files, each with the type its name says. */
export function readPictures(paths: string[]): Promise<File[]> {
  return Promise.all(
    paths.map(async (path) => {
      const name = basename(path)
      const type = IMAGE_TYPES[name.split('.').pop()!.toLowerCase()] ?? ''
      return new File([(await readFile(path)) as Uint8Array<ArrayBuffer>], name, { type })
    }),
  )
}

/** Ask for one file with one of these extensions. Resolves to null when cancelled. */
export async function pickFile(what: string, extensions: string[], type: (name: string) => string = () => ''): Promise<File | null> {
  if (!isTauri) {
    return new Promise((resolve) => {
      const input = document.createElement('input')
      input.type = 'file'
      input.accept = extensions.map((ext) => `.${ext}`).join(',')
      input.onchange = () => resolve(input.files?.[0] ?? null)
      input.oncancel = () => resolve(null)
      input.click()
    })
  }
  const { open } = await dialog()
  const path = await open({ multiple: false, directory: false, filters: [{ name: what, extensions: anyCase(extensions) }] })
  if (typeof path !== 'string') return null
  return new File([(await readFile(path)) as Uint8Array<ArrayBuffer>], basename(path), { type: type(path) })
}

export async function fileToOpened(file: File): Promise<OpenedFile> {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const path = `browser:/${crypto.randomUUID()}/${file.name}`
  browserFiles.set(path, bytes)
  return { path, name: file.name, bytes }
}

/** What a save dialog suggests: `name` in the folder of the file at `near`, if that's on this computer. */
function suggestedPath(name: string, near?: string | null): string {
  if (!near || near.startsWith('browser:') || near.startsWith('remote:')) return name
  return near.slice(0, Math.max(near.lastIndexOf('/'), near.lastIndexOf('\\')) + 1) + name
}

/**
 * Ask where to save, starting in the folder of the file at `near`, which it's a copy of. `offered`:
 * the extensions to choose from, the suggested one first, if not the kind's own (see
 * lib/officeTypes.ts). Returns null when cancelled.
 */
export async function pickSavePath(suggestedName: string, kind: DocKind, near?: string | null, offered?: string[] | null): Promise<string | null> {
  const own = near?.split('.').pop()?.toLowerCase()
  // A .bib file saved as another stays one, rather than becoming .txt.
  const ext = kind === 'txt' && own && KINDS[kind].extensions.includes(own) ? own : (offered?.[0] ?? KINDS[kind].extensions[0])
  const name = suggestedName.toLowerCase().endsWith('.' + ext) ? suggestedName : `${suggestedName}.${ext}`
  if (!isTauri) return `browser:/${crypto.randomUUID()}/${name}`
  const { save } = await dialog()
  const path = await save({
    defaultPath: suggestedPath(name, near),
    filters: [{ name: KINDS[kind].label, extensions: kind === 'txt' ? [ext] : (offered ?? KINDS[kind].saveExtensions ?? KINDS[kind].extensions) }],
  })
  if (!path) return null
  if (kindFromPath(path)) return path
  // The dialog can leave out the extension if the user deletes it, and then hasn't asked about
  // the file this becomes.
  return confirmReplace(`${path}.${ext}`)
}

/** Like pickSavePath, for a file of any kind, whose `name` has its extension already. */
export async function pickAnyPath(name: string, near?: string | null): Promise<string | null> {
  if (!isTauri) return `browser:/${crypto.randomUUID()}/${name}`
  const { save } = await dialog()
  return await save({ defaultPath: suggestedPath(name, near) })
}

/** The system's own notification, when Writan isn't the app in front. */
export async function notifyAway(title: string, body: string): Promise<void> {
  if (!isTauri || document.hasFocus()) return
  const { invoke } = await core()
  await invoke('notify', { title, body }).catch((err) => console.warn('Notification', err))
}

/** What to do when a part of Writan that loads the first time it's used doesn't. The app has every part on the computer; a browser downloads them. */
export const CANT_LOAD = isTauri ? 'A part of Writan didn’t load. Restart Writan, and install it again if that doesn’t help.' : 'Check your internet connection and try again.'

/** `path`, or null when a file is there and the user keeps it. */
export async function confirmReplace(path: string): Promise<string | null> {
  if (!(await pathExists(path))) return path
  const ok = await confirmDialog(`“${basename(path)}” already exists. Saving replaces it.`, { title: 'Replace file?', okLabel: 'Replace', danger: true })
  return ok ? path : null
}

/** Asks a yes-or-no question in the app's own dialog. Resolves true for the OK button. */
export async function confirmDialog(
  message: string,
  opts: { title?: string; okLabel?: string; cancelLabel?: string; kind?: 'warning' | 'info'; danger?: boolean; unasked?: boolean } = {},
): Promise<boolean> {
  const answer = await showDialog({
    kind: opts.kind ?? 'warning',
    unasked: opts.unasked,
    title: opts.title ?? message,
    message: opts.title ? message : undefined,
    buttons: [
      { label: opts.cancelLabel ?? 'Cancel', value: 'cancel' },
      { label: opts.okLabel ?? 'OK', value: 'ok', primary: true, danger: opts.danger },
    ],
    cancelValue: 'cancel',
  })
  return answer === 'ok'
}

/** `unasked`: see DialogRequest. */
export async function showMessage(message: string, title?: string, unasked = false): Promise<void> {
  await showDialog({
    kind: 'info',
    unasked,
    title: title ?? message,
    message: title ? message : undefined,
    buttons: [{ label: 'OK', value: 'ok', primary: true }],
    cancelValue: 'ok',
  })
}

export async function showError(message: string, title?: string, unasked = false): Promise<void> {
  // What marks a server that can't be reached (lib/servers.ts) is for the page, not the person.
  message = message.replaceAll('__WRITAN_OFFLINE__', '')
  await showDialog({
    kind: 'error',
    unasked,
    title: title ?? message,
    message: title ? message : undefined,
    buttons: [{ label: 'OK', value: 'ok', primary: true }],
    cancelValue: 'ok',
  })
}

/** Web and email links: the only kinds a document may open (never javascript:, file: or another app's scheme). */
export const isWebLink = (url: string) => !/[\u0000-\u001f\u007f]/.test(url) && /^(https?:\/\/|mailto:)/i.test(url)

/** Open a link in the browser or mail app. Anything else is refused with a message, never thrown. */
export async function openExternal(url: string): Promise<void> {
  if (!isWebLink(url)) {
    await showError(url.length > 200 ? url.slice(0, 200) + '…' : url, 'Writan opens only web and email links')
    return
  }
  if (!isTauri) {
    window.open(url, '_blank', 'noopener')
    return
  }
  try {
    const { openUrl } = await import('@tauri-apps/plugin-opener')
    await openUrl(url)
  } catch (err) {
    await showError(String(err), 'Couldn’t open the link')
  }
}

export async function revealInFinder(path: string): Promise<void> {
  // A file on another computer has no folder here to show.
  if (!isTauri || path.startsWith('browser:') || path.startsWith('remote:')) return
  const { revealItemInDir } = await import('@tauri-apps/plugin-opener')
  await revealItemInDir(path)
}

/** A file or folder the OS asked Writan to open. `as: 'docx'`: a PDF to open as a Word document
 * (`writan --as docx`, or Open as Word document in the file manager's right-click menu). */
export interface PendingOpen {
  path: string
  as?: 'docx'
}

export async function takePendingOpens(): Promise<PendingOpen[]> {
  if (!isTauri) return []
  const { invoke } = await core()
  return invoke<PendingOpen[]>('take_pending_opens')
}

export interface CliStatus {
  /** Settings can install it (a Mac). */
  supported: boolean
  installed: boolean
  /** Something else called `writan` is in the way. */
  taken: boolean
  path: string
}

/** The `writan` shell command (src-tauri/src/cli.rs). */
export async function cliStatus(): Promise<CliStatus> {
  if (!isTauri) return { supported: false, installed: false, taken: false, path: '' }
  const { invoke } = await core()
  return invoke<CliStatus>('cli_status')
}

/** Install or remove it. Resolves false when the password prompt was cancelled. */
export async function setCliInstalled(on: boolean): Promise<boolean> {
  const { invoke } = await core()
  try {
    await invoke(on ? 'cli_install' : 'cli_uninstall')
    return true
  } catch (err) {
    if (String(err) === 'cancelled') return false
    throw err
  }
}

export async function quitApp(): Promise<void> {
  if (!isTauri) return
  const { invoke } = await core()
  await invoke('quit_app')
}

/** Removes Writan Dev and everything it keeps, then quits (src-tauri/src/dev_copy.rs). */
export async function removeDevCopy(): Promise<void> {
  const { invoke } = await core()
  const byHand = await invoke<string[]>('remove_dev_copy')
  if (byHand.length) await showError(byHand.join('\n'), 'Do the rest by hand')
  await invoke('quit_app')
}

type Unlisten = () => void

export async function listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten> {
  if (!isTauri) return () => {}
  const { listen } = await import('@tauri-apps/api/event')
  return listen<T>(event, (e) => handler(e.payload))
}

/** Files dragged from Finder onto the window, and where on the page they are, or null once they've left. */
export async function onFileDrop(handler: (paths: string[], at: { x: number; y: number }) => void, onHover: (at: { paths: string[]; x: number; y: number } | null) => void): Promise<Unlisten> {
  if (!isTauri) return () => {}
  const { getCurrentWebview } = await import('@tauri-apps/api/webview')
  // Tauri calls every position physical, but only on Windows is it in the screen's pixels.
  const scale = () => (isWindows ? window.devicePixelRatio : 1)
  let paths: string[] = []
  return getCurrentWebview().onDragDropEvent((event) => {
    const p = event.payload
    if (p.type === 'leave') return onHover(null)
    const at = { x: p.position.x / scale(), y: p.position.y / scale() }
    if (p.type === 'drop') {
      onHover(null)
      return handler(p.paths, at)
    }
    // Only the first event of a drag says what's dragged.
    if (p.type === 'enter') paths = p.paths
    onHover({ paths, ...at })
  })
}

/** Intercept the window close button so unsaved tabs can prompt. `ask` closes the window with what it's given. */
export async function onCloseRequested(ask: (close: () => Promise<void>) => Promise<void>): Promise<Unlisten> {
  if (!isTauri) return () => {}
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  const win = getCurrentWindow()
  return win.onCloseRequested(async (event) => {
    event.preventDefault()
    await ask(() => win.destroy())
  })
}

/** Takes the window away while Writan finishes something before it quits, and returns whether it did.
 * Not in full screen, where macOS would leave an empty space. */
export async function hideWindow(): Promise<boolean> {
  if (!isTauri) return false
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  const win = getCurrentWindow()
  if (await win.isFullscreen()) return false
  await win.hide()
  return true
}
export async function showWindow(): Promise<void> {
  if (!isTauri) return
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  await getCurrentWindow().show()
}
/** Whether the window is there. After `hideWindow`, opening Writan again or a file with it brings it back. */
export async function windowShows(): Promise<boolean> {
  if (!isTauri) return true
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  return getCurrentWindow().isVisible()
}

/** Asks about a guest's copy of a document `host` shares, whose last changes haven't reached them.
 * `refused`: among them what's typed in a cell that doesn't allow it, which no copy can have. */
export async function askSaveCopy(name: string, host: string, refused: boolean): Promise<'save' | 'discard' | 'cancel'> {
  const answer = await showDialog({
    kind: 'warning',
    title: `Your last changes to “${name}” haven’t reached ${host}`,
    message: refused ? 'The cell you’re typing in doesn’t allow that value, so a copy won’t have it either. To keep it, cancel and change it first.' : 'If you go on, they won’t. Save a copy to keep them.',
    buttons: [
      { label: 'Don’t save', value: 'discard', danger: true },
      { label: 'Cancel', value: 'cancel' },
      { label: 'Save a copy…', value: 'save', primary: true },
    ],
    cancelValue: 'cancel',
  })
  return answer as 'save' | 'discard' | 'cancel'
}

/** “Do you want to save the changes…?”, asked before a document with unsaved changes closes. One that's
 * `shared` keeps them for the next time all the same, for everyone in it, also when it has no file. */
export async function askSaveChanges(name: string, shared?: 'file' | 'no file'): Promise<'save' | 'discard' | 'cancel'> {
  const kept = {
    file: 'If you don’t, the file stays as it is. The people you share it with keep the changes, and they’re back when you open it again.',
    'no file': 'If you don’t, Writan keeps it with everyone’s changes, and offers it the next time it starts.',
  }
  const answer = await showDialog({
    kind: 'warning',
    title: `Do you want to save the changes you made to “${name}”?`,
    message: shared ? kept[shared] : 'Your changes will be lost if you don’t save them.',
    buttons: [
      { label: 'Don’t save', value: 'discard', danger: !shared },
      { label: 'Cancel', value: 'cancel' },
      { label: 'Save', value: 'save', primary: true },
    ],
    cancelValue: 'cancel',
  })
  return answer as 'save' | 'discard' | 'cancel'
}

/** Asks before a save over a signed PDF that makes its certificate signature invalid. */
export async function askBreakSignature(name: string, unasked = false): Promise<'copy' | 'save' | 'cancel'> {
  const answer = await showDialog({
    kind: 'warning',
    unasked,
    title: `Saving makes the signature on “${name}” invalid`,
    message: 'This PDF has a certificate signature, which only fits the file as it was signed. Save your changes as a copy to keep the signed file as it is.',
    buttons: [
      { label: 'Save anyway', value: 'save', danger: true },
      { label: 'Cancel', value: 'cancel' },
      { label: 'Save a copy…', value: 'copy', primary: true },
    ],
    cancelValue: 'cancel',
  })
  return answer as 'copy' | 'save' | 'cancel'
}

/** Asks what to do with a save when the file changed since it was opened. `again`: it changed once more while they chose. */
export async function askSaveConflict(name: string, again: boolean, unasked = false): Promise<'compare' | 'both' | 'replace' | 'cancel'> {
  const answer = await showDialog({
    kind: 'warning',
    unasked,
    title: again ? `“${name}” changed on disk again` : `“${name}” changed on disk`,
    message: `${again ? 'It was changed once more while you were choosing.' : 'It was changed in another app or another tab since you opened it here.'} Keep both saves your version as a new file next to it. Replace saves over it and keeps the other version in version history.`,
    buttons: [
      { label: 'Replace', value: 'replace', danger: true },
      { label: 'Cancel', value: 'cancel' },
      { label: 'Compare', value: 'compare' },
      { label: 'Keep both', value: 'both', primary: true },
    ],
    cancelValue: 'cancel',
  })
  return answer as 'compare' | 'both' | 'replace' | 'cancel'
}

// In a browser, going full screen takes a moment. Turning it off before then has to wait for it.
let wantsFullscreen = false
let entering: Promise<void> | undefined

export async function setFullscreen(on: boolean): Promise<void> {
  if (!isTauri) {
    wantsFullscreen = on
    if (on) return (entering = document.documentElement.requestFullscreen?.().catch(() => {}))
    await entering
    if (!wantsFullscreen && document.fullscreenElement) await document.exitFullscreen().catch(() => {})
    return
  }
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  await getCurrentWindow().setFullscreen(on)
}

export async function toggleFullscreen(): Promise<void> {
  if (!isTauri) return setFullscreen(!document.fullscreenElement)
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  const win = getCurrentWindow()
  await win.setFullscreen(!(await win.isFullscreen()))
}

export async function toggleMaximize(): Promise<void> {
  if (!isTauri) return
  const { getCurrentWindow } = await import('@tauri-apps/api/window')
  await getCurrentWindow().toggleMaximize()
}

/** Save bytes somewhere the user picks, starting in the folder of the file at `near`, and protected if there's a `password`. Resolves false when cancelled. */
export async function saveBytesAs(name: string, bytes: Uint8Array, near?: string | null, password?: string, from?: string): Promise<boolean> {
  const protect = async (file: Uint8Array) => (password === undefined ? file : (await import('../engine/crypt/client')).protectDocument(file, password))
  if (!isTauri) {
    download(name, await protect(bytes))
    return true
  }
  const ext = name.includes('.') ? name.split('.').pop()! : ''
  const { save } = await dialog()
  let path = await save({ defaultPath: suggestedPath(name, near), filters: ext ? [{ name: ext.toUpperCase(), extensions: [ext] }] : [] })
  // Linux's dialog leaves the name as it was typed. See pickSavePath.
  if (path && ext && !path.toLowerCase().endsWith(`.${ext.toLowerCase()}`) && !kindFromPath(path)) path = await confirmReplace(`${path}.${ext}`)
  if (!path) return false
  copyKeptOut({ tab: from, file: near }, { file: path })
  // An Office file's type goes with the name picked.
  await writeFile(path, await protect(await asFileType(bytes, path)))
  return true
}

export function download(name: string, bytes: Uint8Array) {
  const url = URL.createObjectURL(new Blob([bytes as BlobPart]))
  const a = document.createElement('a')
  a.href = url
  a.download = name
  a.click()
  setTimeout(() => URL.revokeObjectURL(url), 10_000)
}
