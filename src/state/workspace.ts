import { create } from 'zustand'
import { digest } from '../lib/digest'
import type { DocKind } from '../lib/kinds'
import { KINDS, isKnownKind, kindFromPath, stripExtension } from '../lib/kinds'
import { convertedFrom, newName, pictureExtensions, type OldFormat } from '../lib/oldFormats'
import { asFileType, isProtected, isTemplate, ownCopy, saveExtensions } from '../lib/officeTypes'
import * as platform from '../lib/platform'
import { isOffline, isRemotePath, isServerPath } from '../lib/remote'
import { markQuit, lastQuit } from '../lib/quitMark'
import { closeFolderOnQuit, openFolderOf, useFolder } from './folder'
import { kindEnabled, turnOnLatex } from './latex'
import { useSettings } from './settings'
import { findKeptOut } from '../lib/keptOutFile'
import { copyKeptOut, followTabs, moveKeptOut, pruneKeptOut } from './keptOut'
import { track } from './analytics'
import { recordSave } from '../lib/starPrompt'
import { showHidden } from './tileFit'
import { isEngineCold, openClock, openFailed, openRead } from '../lib/analytics/documents'
import { kindOf as usageKind } from '../lib/analytics/events'
import { sniffPicture } from '../lib/images/formats'
import { warmEditor } from '../components/editorLoader'
import type { SlidesPdfSnapshot } from '../engine/slides/pdf'
import type { WordPdfSnapshot } from '../engine/word/pdf'

export const HOME_TAB_ID = 'home'

/**
 * The kinds that open side by side in split view. Markdown and LaTeX have their own
 * source-and-preview split instead.
 */
export const SPLIT_KINDS: ReadonlySet<DocKind> = new Set<DocKind>(['docx', 'pdf'])

export interface DocTab {
  id: string
  kind: DocKind
  title: string
  /** Where the file lives on disk; null until an untitled document is saved. */
  path: string | null
  /** Bytes to load into the editor; null means “start a blank document” unless `deferred` is set. */
  bytes: Uint8Array | null
  /**
   * What the file's password is, once it's typed: `bytes` are then the document without it, and saving
   * protects it again (lib/protection.ts).
   */
  password?: string
  /** A restored file whose bytes have not been read yet; they load the first time the tab is shown. */
  deferred?: boolean
  /** Why a file on a server isn't open yet (components/WaitingTab.tsx). It's `deferred` meanwhile. */
  waiting?: WaitingFor
  /** Bumped to make the editor reload `bytes` (revert, external reload). */
  loadId: number
  dirty: boolean
  /**
   * `bytes` came from crash recovery, not from disk: it stays unsaved until it's saved, even when
   * the editor is back to what it loaded (undo).
   */
  recovered?: boolean | 'part'
  /** Sequential crash-recovery op-log deltas to replay on top of `bytes` when the editor opens. */
  recoveryOps?: string[]
  /** What a crash left half typed: its editor opens that entry again (`openEntry`). */
  openEntry?: string
  /** True when the tab opened from unsaved in-memory bytes (e.g. duplicating a dirty tab) rather than disk. */
  startsDirty?: boolean
  /**
   * Pictures opened together (several at once) share an id here. They show as one tab, with a
   * sidebar listing them in the order File › Export as PDF puts them, and each stays its own file.
   */
  group?: string
  /**
   * A picture opened out of the document in this tab (lib/editPicture.ts). It has no file:
   * saving it puts the edited picture back in that document.
   */
  embeddedIn?: string
  /** A copy of such a picture, out of a document with a password: until it has a file, crash recovery doesn't keep it. */
  unkept?: boolean
  /** The file this tab without one was made from (a converted copy): its save dialog starts there. */
  near?: string | null
  /**
   * A new document made from the template at `near`. While its server is away (`waiting`), the tab
   * has the template's path to read it from, and gives that up once it has: it's never saved there.
   */
  fromTemplate?: boolean
  /** The older format this document was converted from (lib/oldFormats.ts), when its file's name doesn't say. */
  importedFrom?: OldFormat
  /** The name of the older file this document was converted from, once it's saved as a new one beside it. */
  savedFrom?: string
}

export interface WaitingFor {
  /**
   * `offline`: its server can't be reached, and it opens once it can. The other two are about kept
   * edits: `gone`, the server no longer has the version they were made on, and `failed`, putting
   * them back didn't work.
   */
  state: 'connecting' | 'offline' | 'gone' | 'failed'
  /** Unsaved edits to it are kept on this computer (lib/recovery.ts). */
  edits: boolean
  message?: string
}

/** The file a tab's save dialogs start beside: its own, or the one it came from. */
export function saveNear(tab: DocTab): string | null {
  const owner = tab.embeddedIn && useWorkspace.getState().tabs.find((t) => t.id === tab.embeddedIn)
  return tab.path ?? tab.near ?? (owner ? owner.path : null)
}

/**
 * A new document made from a template, as Office opens one: named after it, with no file until it's
 * saved, so the template can't be written over by accident. A session that had the template itself
 * open (saved with Save As) reopens that file instead.
 */
function fromTemplate(path: string, kind: DocKind, bytes: Uint8Array): DocTab {
  return { id: newId(), kind, title: stripExtension(platform.basename(path)), path: null, near: path, fromTemplate: true, bytes, loadId: 0, dirty: false }
}

/** The kinds whose files can have a password Writan types in for them. PDFs ask for their own. */
const OFFICE: ReadonlySet<DocKind> = new Set<DocKind>(['docx', 'pptx', 'xlsx'])

/** Tabs whose file is getting another password (lib/protection.ts, `setPassword`). None can start a session. */
export const changingPassword = new Set<string>()

/** Whether a tab's file still waits for its password. */
export const isLocked = (tab: DocTab) => !!tab.bytes && isProtected(tab.bytes)

/** What a tab's file is written as: the document, protected if it has a password. */
const toWrite = async (document: Uint8Array, password: string | undefined) => (password === undefined ? document : (await import('../engine/crypt/client')).protectDocument(document, password))

/** A tab's password for its file as it was just read again: none if the file no longer has one. */
const passwordFor = (tab: DocTab, file: Uint8Array) => (isProtected(file) ? tab.password : undefined)

/** Whether a tab's document can be renamed here: not someone else's, one still waiting for its server,
 * or a picture that goes back into a document. */
export const canRename = (tab: DocTab) => collabHooks.keeper(tab.id) === null && !tab.embeddedIn && !tab.waiting && !tab.path?.startsWith('browser:')

/** The tab `openPaths` just showed for a file: the file's own, or the document made from a template. */
export function tabOpenedFrom(path: string): DocTab | undefined {
  const { tabs, activeId } = useWorkspace.getState()
  return tabs.find((t) => t.path === path) ?? tabs.find((t) => t.id === activeId && t.near === path)
}

/** One tab in the tab bar: a document, or the pictures of a group. */
export interface StripEntry {
  /** The tab it stands for: the document, or the group's picture in front (or last in front). */
  id: string
  group?: string
  members: DocTab[]
}

/** Each group's picture last in front, so its tab comes back to it. */
const lastInGroup = new Map<string, string>()

/** The tab bar's entries, in order: a group sits where its first picture is. */
export function stripEntries(tabs: DocTab[], activeId: string): StripEntry[] {
  const entries: StripEntry[] = []
  const byGroup = new Map<string, StripEntry>()
  for (const tab of tabs) {
    if (!tab.group) {
      entries.push({ id: tab.id, members: [tab] })
      continue
    }
    const entry = byGroup.get(tab.group)
    if (entry) entry.members.push(tab)
    else {
      const created = { id: tab.id, group: tab.group, members: [tab] }
      byGroup.set(tab.group, created)
      entries.push(created)
    }
  }
  for (const entry of byGroup.values()) {
    const front = entry.members.find((t) => t.id === activeId) ?? entry.members.find((t) => t.id === lastInGroup.get(entry.group!))
    entry.id = front?.id ?? entry.members[0].id
  }
  return entries
}

/** The pictures in a group, in their order. */
export const groupMembers = (tabs: DocTab[], group: string) => tabs.filter((t) => t.group === group)

/** Open pictures as one group when there are several, in name order (1, 2, 10). */
function groupPictures(tabs: DocTab[]): DocTab[] {
  const pictures = tabs.filter((t) => t.kind === 'image')
  if (pictures.length < 2) return tabs
  const group = newId()
  const sorted = [...pictures].sort((a, b) => a.title.localeCompare(b.title, undefined, { numeric: true, sensitivity: 'base' }))
  return [...tabs.filter((t) => t.kind !== 'image'), ...sorted.map((t) => ({ ...t, group }))]
}

export interface RecentFile {
  path: string
  kind: DocKind
  openedAt: number
  /** The folder that was open around it when it was opened. Home shows that instead of the file. */
  folder?: string
}

/** What every editor exposes to the shell (save, find, zoom, print). */
export interface EditorHandle {
  /** `to` is the path these are saved to when it isn't the file's own: a picture is written as the type that names. */
  getBytes(to?: string): Promise<Uint8Array>
  /** CSV export from live values; `undefined` defers to the conversion worker. */
  exportCsv?(): Uint8Array | undefined
  /** Markdown from live values, for Copy as Markdown; `undefined` defers to the conversion worker. */
  exportMarkdown?(): Uint8Array | undefined
  /** PDF export from the live document; `undefined` defers to the save-and-convert path. */
  exportSheetPdf?(name: string, folder: string, signal?: AbortSignal): Promise<Uint8Array | undefined>
  /** Password used to unlock an encrypted PDF, if any. */
  getPassword?: () => string
  /** Which of a PDF's layers are switched, by object number: true for shown. */
  getLayers?: () => Record<number, boolean>
  /** What a picture converts to: JPG, or PNG when it has see-through parts. Null when it's that already. */
  pictureTarget?(): 'jpg' | 'png' | null
  /** The picture, with its edits, as `format`. */
  encodePicture?(format: 'jpg' | 'png'): Promise<Uint8Array>
  /** Print-layout snapshot for PDF export; other views use the saved document. */
  wordPdfSnapshot?(): Promise<WordPdfSnapshot | undefined> | undefined
  slidesPdfSnapshot?(): Promise<SlidesPdfSnapshot | undefined>
  /** Commit pending input before taking the save snapshot. */
  prepareSave?(): void
  /** Commit pending input and wait until it counts as a change. */
  commitPending?(): Promise<void>
  /**
   * Whether saving `bytes` (what getBytes last gave) over the file would make its certificate
   * signature invalid, or without them, saving it as it is now. Save asks first, and autosave waits for that.
   */
  breaksSignature?(bytes?: Uint8Array): boolean
  /** The user agreed to that, or the changes went to a copy: don't ask again. */
  allowBrokenSignature?(): void
  /** Content revision, excluding caret and selection changes. */
  getRevision?(): number | string
  /** Called after a successful save so the editor can reset its own dirty state. */
  markSaved?(): void
  find?(): void
  /** Find with the replace field showing. */
  replace?(): void
  zoom?(direction: 'in' | 'out' | 'reset'): void
  print?(): Promise<void>
  /** Source-and-preview editors (Markdown, LaTeX): read, split, write, or cycle through them. */
  viewMode?(mode: 'read' | 'split' | 'write' | 'cycle'): void
  /**
   * True while the user is partway through an entry that saving would cut short (typing into a
   * PDF form field or text box). Autosave waits for it; the Save command doesn't.
   */
  busy?(): boolean
  /** The document without the entry `busy` is about, which stays open. Crash recovery uses it, so an
   * open cell doesn't hold up what's in the others. */
  committedBytes?(): Promise<Uint8Array>
  /**
   * Settles once taking those bytes needn't wait. Crash recovery waits for this before it empties the
   * journal, so an edit made meanwhile isn't both in the bytes and in the journal after them, or in neither.
   */
  beforeSnapshot?(): Promise<void>
  /** What's still being typed in a cell or form field, and where, for crash recovery to keep beside the document. */
  openEntry?(): string | null
  /** Whether what's being typed can't go in the document: a cell's data validation stops it. It stays in the cell, and what's saved doesn't have it. */
  refuses?(): boolean
  /** Home's preview of the document, drawn from what the editor already has (see lib/previews). */
  preview?(): Promise<HTMLCanvasElement | null>
  /**
   * What the preview shows besides the saved file (a compiled PDF, which a file it inputs can
   * change), so a new one is drawn again. Null until there's something to show.
   */
  previewKey?(): string | null
  /** Editor shortcuts by id (see state/shortcuts.ts). One that can't run right now answers false, and the key goes on to the document. */
  actions?: Record<string, () => boolean | void>
  /** Whether keys for objects and slides (`objectKeys` in state/shortcuts.ts) do nothing now. */
  objectKeysOff?(): boolean
  /**
   * Drain pending crash-recovery op-log deltas since the last checkpoint.
   * Returns `''` when unchanged, a JSON delta string to append to the WAL, or `null` to request a full snapshot.
   */
  takeRecoveryDelta?(): string | null
  /** Start or reset the crash-recovery op-log journal at the current document state. */
  resetRecoveryJournal?(): void
}

/** Told of every change made in a tab's document (a picture's thumbnail redraws). */
const editListeners = new Set<(tabId: string) => void>()
export function onEdited(listener: (tabId: string) => void): () => void {
  editListeners.add(listener)
  return () => void editListeners.delete(listener)
}

const handles = new Map<string, EditorHandle>()
export const registerEditor = (tabId: string, handle: EditorHandle) => {
  handles.set(tabId, handle)
  if (handle.preview) void import('../lib/previews/capture').then((m) => { if (handles.get(tabId) === handle) m.watch(tabId) }).catch(() => {})
  return () => {
    if (handles.get(tabId) === handle) handles.delete(tabId)
  }
}
export const getEditor = (tabId: string) => handles.get(tabId)

/**
 * Whether a crash left something of a tab that isn't back yet, as while its password is asked for: edits, or
 * what was being typed. Its bytes don't have that, and its editor, if it's there already, doesn't either.
 */
export const notBack = (tab: DocTab) => !!tab.recoveryOps?.length || !!tab.openEntry

/** Tabs whose editor loads in the background though nobody has looked at them yet, for an AI
 * agent to work in (App.tsx `EditorSlot`). */
export const useWoken = create<Record<string, true>>(() => ({}))
export function wakeTab(tabId: string) {
  void ensureTabLoaded(tabId)
  if (!useWoken.getState()[tabId]) useWoken.setState({ [tabId]: true })
}

const pendingDeferredLoads = new Map<string, Promise<void>>()

/** Edits kept of a server's file, for a tab that waits to have them put back. */
export const keptEdits = new Map<string, RecoveredDoc>()

export function setWaiting(tabId: string, waiting: WaitingFor) {
  useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId && t.deferred ? { ...t, waiting } : t)) }))
}

/** Puts the edits kept of a server's file back on the version they were made on. */
const loadKeptEdits = async (tabId: string): Promise<void> => (await import('./serverTabs')).loadKeptEdits(tabId)

/**
 * Reads a restored tab's file the first time anyone shows it. Inactive restored tabs therefore
 * cost no disk read, memory or digest at launch. Deduplicated per tab. A file that went missing
 * is dropped when reached, as a missing file is left out while restoring.
 */
export function ensureTabLoaded(tabId: string): Promise<void> {
  const inflight = pendingDeferredLoads.get(tabId)
  if (inflight) return inflight
  const initial = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  // Shown while it waits for its server: that may be back.
  if (initial?.waiting?.state === 'offline' && initial.waiting.edits) return loadKeptEdits(tabId)
  if (!initial?.deferred || !initial.path || initial.dirty || initial.recovered) return Promise.resolve()
  const { path, title } = initial
  // Snapshot cold-engine state before overlapping editor/WASM loading with the disk read.
  const cold = isEngineCold(initial.kind)
  warmEditor(initial.kind)
  const started = openClock()
  const job = (async () => {
    try {
      const { fromTemplate } = initial
      const file = await platform.readFile(path, { hold: !fromTemplate })
      // Recovery may have supplied newer unsaved bytes while this read was in flight.
      const overtaken = () => {
        const now = useWorkspace.getState().tabs.find((t) => t.id === tabId)
        return !now?.deferred || now.path !== path || now.dirty || now.recovered
      }
      if (overtaken()) return
      const shared = fromTemplate || !OFFICE.has(initial.kind) ? null : await collabHooks.goOn(tabId, path, file)
      if (overtaken()) {
        // The tab has another document's bytes now, and its people would wait for changes from nobody.
        if (shared) collabHooks.pause(tabId)
        return
      }
      const bytes = shared ?? file
      if (!fromTemplate) await remember(tabId, file, false)
      openRead(tabId, path, initial.kind, bytes.length, started, { source: 'restore', background: false, engineCold: cold })
      useWorkspace.setState((state) => ({
        tabs: state.tabs.map((t) => (t.id === tabId && t.deferred && !t.dirty && !t.recovered ? { ...t, ...(fromTemplate ? { path: null, near: path } : {}), bytes, startsDirty: !!shared || undefined, deferred: false, waiting: undefined } : t)),
      }))
    } catch (err) {
      // This read can lose a race with crash recovery, which already replaced the shell with the
      // newer unsaved document: a stale disk failure must not delete that tab.
      // Checked again after every await: recovery can adopt the tab at any of them.
      const stillShell = () => {
        const t = useWorkspace.getState().tabs.find((t) => t.id === tabId)
        return !!t?.deferred && !t.recovered && !t.dirty && t.path === path
      }
      if (!stillShell()) return
      // A server that can't be reached says nothing about the file: the tab waits for it.
      const wait = (err: unknown) => {
        if (!isOffline(err)) return false
        serverHooks.failed(path, err)
        setWaiting(tabId, { state: 'offline', edits: false, message: saveError(err) })
        return true
      }
      if (wait(err)) return
      let away: unknown
      const missing = !(await platform.pathExists(path).catch((e) => void (away = e)))
      if (!stillShell() || wait(away)) return
      if (missing) useWorkspace.getState().removeRecent(path)
      openFailed(path, initial.kind, 'read')
      disk.delete(tabId)
      useWorkspace.setState((s) => ({
        tabs: s.tabs.filter((t) => t.id !== tabId),
        activeId: s.activeId === tabId ? HOME_TAB_ID : s.activeId,
        split: s.split?.includes(tabId) ? null : s.split,
      }))
      await platform.showError(saveError(err), `Couldn’t open “${title}”`)
    }
  })().finally(() => pendingDeferredLoads.delete(tabId))
  pendingDeferredLoads.set(tabId, job)
  return job
}

/** Counts edits per tab, so a save can tell whether the document changed while it was writing. */
const edits = new Map<string, number>()

/** Bytes last read by a tab, or a digest of its last successful write. */
type DiskState = { bytes: Uint8Array } | { digest: string }
const disk = new Map<string, DiskState>()
export const forgetDisk = (tabId: string) => void disk.delete(tabId)
/** How each picture tab opened out of a document saves (`openPicture`). */
const pictureWriters = new Map<string, (bytes: Uint8Array) => boolean>()
const saves = new Map<string, Promise<void>>()
/** Serialize each tab, including Save As dialogs and changes to its destination. */
const saving = new Map<string, Promise<unknown>>()

export { digest }

function rememberDigest(tabId: string, d: string) {
  disk.set(tabId, { digest: d })
}

async function remember(tabId: string, bytes: Uint8Array, written: boolean) {
  if (written) {
    disk.set(tabId, { digest: await digest(bytes) })
    return
  }
  const entry: DiskState = { bytes }
  disk.set(tabId, entry)
  // Convert idle disk byte buffers into SHA-256 digests off-critical-path so the heap doesn't
  // retain a second copy of every opened/restored file alongside `tab.bytes` and WASM memory.
  void digest(bytes).then((d) => {
    if (disk.get(tabId) === entry) disk.set(tabId, { digest: d })
  })
}

/**
 * Digests of saves to another computer that failed. One may have reached the file all the same,
 * with only its answer lost, so finding it there later isn't someone else's change. A local save
 * that fails wrote nothing.
 */
const unconfirmed = new Map<string, Set<string>>()
/** At most this many a tab: with a retry a minute, a few hours. */
const MAX_UNCONFIRMED = 300

function rememberUnconfirmed(tabId: string, d: string) {
  const seen = unconfirmed.get(tabId) ?? new Set()
  seen.add(d)
  if (seen.size > MAX_UNCONFIRMED) seen.delete(seen.values().next().value!)
  unconfirmed.set(tabId, seen)
}

/** Digest of the file at `path` now, or null when there's none. A failed read aborts the save rather than allow a write. */
async function currentDigest(path: string): Promise<string | null> {
  return (await platform.pathExists(path)) ? digest(await platform.readFile(path)) : null
}

/**
 * Whether `path` is the file a tab has open, also when it's written another way (a link, or other
 * capitals). By the file itself where the backend can tell, so also after another app changed it;
 * otherwise by its contents.
 */
export async function isOwnFile(tab: DocTab, path: string): Promise<boolean> {
  if (path === tab.path) return true
  if (tab.path && (await platform.sameFile(path, tab.path).catch(() => false))) return true
  const own = await diskDigest(tab.id)
  return !!own && (await currentDigest(path)) === own
}

/** Keep conflict checking and writing together, including saves from different tabs. */
async function withSaveLock<T>(path: string, save: () => Promise<T>): Promise<T> {
  const previous = saves.get(path)
  let release!: () => void
  const pending = new Promise<void>((resolve) => { release = resolve })
  saves.set(path, pending)
  try {
    await previous
    return await save()
  } finally {
    release()
    if (saves.get(path) === pending) saves.delete(path)
  }
}

type SaveOptions = { history: boolean; label?: string; quiet?: boolean; unasked?: boolean }
/** Where a save went, and its digest when the app gave one. */
type Saved = { path: string; digest: string | undefined }
/** Notes that a shared document is about to be written to a file, and what replaces what's there now
 * (its digest, if known). Gives what to call once it has been (`collabHooks.saving`). */
type NoteSave = (path: string, bytes: Uint8Array, old: string | null) => Promise<() => void>

/** The tab each tab's Compare opened, so comparing again reuses it. */
const compareTabs = new Map<string, string>()

/** A file's name in its parts: the folder with its separator, the name, and the extension with its dot. */
function splitName(path: string) {
  const file = platform.basename(path)
  const dot = file.lastIndexOf('.')
  const stem = dot > 0 ? file.slice(0, dot) : file
  return { folder: path.slice(0, path.length - file.length), stem, ext: file.slice(stem.length) }
}

/**
 * Save a tab over its own file, unless something else changed it since the tab read it. Then ask
 * what to do (or, when `quiet`, throw `SaveConflict`). Null when nothing was saved.
 */
async function saveOver(tab: DocTab, path: string, bytes: Uint8Array, opts: SaveOptions, note?: NoteSave | null): Promise<Saved | null> {
  const write = async (guard: platform.WriteGuard) => {
    // The browser and the tests' bridge don't check the digest themselves. And a save is only
    // noted when it's sure to be written here: what's there may first need a question.
    const check = note || !(await platform.supportsCasWrite())
    if ((guard.expectedSha256 && check && (await currentDigest(path)) !== guard.expectedSha256) || (guard.noClobber && note && (await platform.pathExists(path)))) {
      throw new platform.SaveConflict()
    }
    const written = await note?.(path, bytes, guard.expectedSha256 ?? null)
    const digest = await platform.writeFile(path, bytes, { hold: true, history: opts.history, label: opts.label, ...guard })
    written?.()
    return digest
  }
  let guard: platform.WriteGuard = { expectedSha256: (await diskDigest(tab.id)) ?? undefined }
  let asked = false
  let touched = 0
  for (;;) {
    try {
      return { path, digest: await write(guard) }
    } catch (err) {
      const conflict = err instanceof platform.SaveConflict || (guard.noClobber && (await platform.pathExists(path)))
      if (!conflict) {
        if (isRemotePath(path)) rememberUnconfirmed(tab.id, await digest(bytes))
        throw err
      }
    }
    const now = await currentDigest(path)
    // Already what this save would write.
    if (now && now === (await digest(bytes))) {
      ;(await note?.(path, bytes, now))?.()
      return { path, digest: now }
    }
    // An earlier save of this tab's own, or a file that was touched but not changed.
    if (now && (unconfirmed.get(tab.id)?.has(now) || (now === guard.expectedSha256 && touched++ < 3))) {
      guard = { ...guard, expectedSha256: now }
      continue
    }
    if (opts.quiet) throw new platform.SaveConflict(`“${tab.title}” was changed in another app or tab. Save it yourself to choose which to keep.`)
    if (now === null) {
      const ok = await platform.confirmDialog('It was moved or deleted since you opened it here. Save puts this version in its place.', { title: `“${tab.title}” isn’t there anymore`, okLabel: 'Save', unasked: opts.unasked })
      if (!ok) return null
      guard = { noClobber: true }
      continue
    }
    const choice = await platform.askSaveConflict(tab.title, asked, opts.unasked)
    asked = true
    if (choice === 'compare') await openToCompare(tab, path)
    if (choice === 'both') return saveBeside(path, bytes, opts, note)
    if (choice !== 'replace') return null
    guard = { expectedSha256: now, keepCurrent: true }
  }
}

/** Where a document converted from the older file at `path` is saved: beside it, under a name no file has. */
async function freeName(path: string, format: OldFormat): Promise<string> {
  for (let n = 1; ; n++) {
    const to = newName(path, format, n)
    if (!useWorkspace.getState().tabs.some((t) => t.path === to) && !(await platform.pathExists(to))) return to
  }
}

/** Save as a new file beside `path`, named like “Report (my version).docx”, never over another file. */
async function saveBeside(path: string, bytes: Uint8Array, opts: SaveOptions, note?: NoteSave | null): Promise<Saved> {
  const { folder, stem, ext } = splitName(path)
  const name = stem.replace(/ \(my version(?: \d+)?\)$/, '')
  for (let n = 1; ; n++) {
    const to = `${folder}${name} (my version${n > 1 ? ` ${n}` : ''})${ext}`
    if (useWorkspace.getState().tabs.some((t) => t.path === to) || (await platform.pathExists(to))) continue
    try {
      const written = await note?.(to, bytes, null)
      const digest = await platform.writeFile(to, bytes, { hold: true, history: opts.history, label: opts.label, noClobber: true })
      written?.()
      return { path: to, digest }
    } catch (err) {
      // Another file took the name in the meantime: try the next one.
      if (!(await platform.pathExists(to))) throw err
    }
  }
}

/** Open the file as it is on disk now beside the tab, as a document of its own with no file, so saving it can't write over the original. */
async function openToCompare(tab: DocTab, path: string) {
  const bytes = await platform.readFile(path)
  const ws = useWorkspace.getState()
  const { stem, ext } = splitName(path)
  // It opens next to the tab in front, which another tab's save may not be.
  ws.activate(tab.id)
  const id = ws.openUnsaved(bytes, `${stem} (on disk)${ext}`, { replace: compareTabs.get(tab.id), near: path, password: passwordFor(tab, bytes) })
  if (!id) return
  compareTabs.set(tab.id, id)
  if (!SPLIT_KINDS.has(tab.kind)) return
  ws.activate(tab.id)
  await ws.splitWith(id)
  // The pane with the person's own version keeps the focus.
  ws.activate(tab.id)
}

/** Why a save failed, in a sentence: no "Error:" in front, never empty. */
export function saveError(err: unknown): string {
  const message = err instanceof Error ? err.message : String(err ?? '')
  return message.replace(/^Error:\s*/, '').replace('__WRITAN_OFFLINE__', '').trim() || 'The file couldn’t be written.'
}

/** Shows a file's new version in a tab that has nothing unsaved, after another program saved it. */
export async function reloadClean(tabId: string): Promise<void> {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  // Sharing starts everyone from the bytes it has.
  if (!tab?.path || tab.dirty || tab.deferred || collabHooks.hosting(tabId)) return
  const before = edits.get(tabId)
  const bytes = await platform.readFile(tab.path, { hold: true }).catch(() => null)
  const now = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  // Typed in meanwhile: its next save finds the conflict.
  if (!bytes || !now || now.dirty || now.path !== tab.path || now.loadId !== tab.loadId || edits.get(tabId) !== before || saving.has(tabId)) return
  await remember(tabId, bytes, false)
  useWorkspace.getState().reloadBytes(tabId, bytes)
}

/** Autosave plugs in here (see lib/autosave.ts); until it does, nothing autosaves. */
export const autosaveHooks = {
  /** A tab's document just changed. */
  edited: (_tabId: string) => {},
  /** A recovered tab's document is back to the bytes it was recovered with. */
  unchanged: (_tabId: string) => {},
  /** Save a tab now if autosave covers it. Resolves true once its changes are on disk. */
  flush: async (_tabId: string) => false,
  /** Hold a tab's timed autosaves while a question about its changes is open; the result lets them go on. */
  hold: (_tabId: string) => () => {},
}

/** Home's previews plug in here (see lib/previews/capture.ts) once an editor that draws one opens. */
export const previewHooks = {
  /** A tab's document was written to its file. */
  saved: (_tabId: string) => {},
  /** What a tab's preview shows changed without a save (a LaTeX compile finished). */
  redraw: (_tabId: string) => {},
  /** A tab is closing. Cancel any preview that still depends on the open editor. */
  closing: (_tabId: string) => {},
}

/** Files left Recent, so their previews go (`null`: all of them). */
function forgetPreviews(paths: string[] | null) {
  if (paths && !paths.length) return
  void import('../lib/previews/store').then((m) => m.forgetPreviews(paths)).catch(() => {})
}

/** Sharing plugs in here (see collab/session.ts). */
export const collabHooks = {
  /** Who keeps the file, for a tab that follows a document someone else is sharing; null
   * otherwise. Such a tab isn't a file here: its changes go to them, and they save. */
  keeper: (_tabId: string): string | null => null,
  /** Whether such a tab has lost its connection to them, so its changes wait here. */
  offline: (_tabId: string): boolean => false,
  /** For such a tab, waits a moment (3 seconds, or `within` ms) for what was done here to reach them;
   * true once it has. */
  settled: async (_tabId: string, _within?: number): Promise<boolean> => false,
  /** For a tab that shares its document: gets what the others haven't sent yet, for a few seconds
   * at most, and takes no more of their changes, so that what's saved next has all that count.
   * Returns how to call it off: the tab goes on sharing, and their changes count again. */
  collect: async (_tabId: string): Promise<() => void> => () => {},
  /** Such a tab is about to be saved: waits a moment for what was done here to be shared. */
  beforeSaving: async (_tabId: string): Promise<void> => {},
  /** The bytes to save such a tab's document at a path were taken just now: how to note each time
   * they're written. Null when there's nothing to note. */
  saving: (_tabId: string): NoteSave | null => null,
  /** A tab's file is about to get another name. For one that shares its document: how to note where
   * it goes, right before it does, which gives what to call after, with whether it did. `not yet` when
   * that can't be noted now, and null when there's nothing to note. */
  moving: (_tabId: string): ((path: string) => Promise<(moved: boolean) => Promise<void>>) | 'not yet' | null => null,
  /** Whether this tab shares its document with others, who'd lose it if the tab loaded other bytes. */
  hosting: (_tabId: string): boolean => false,
  /** Whether that only pauses when the tab closes, with everyone's changes kept on this computer. */
  pauses: (_tabId: string): boolean => false,
  /** Whether its document is in a session at all, also one for this computer's agents only. */
  inSession: (_tabId: string): boolean => false,
  /** Whether the document at `path` was shared from here, and its sharing is paused. */
  paused: async (_path: string): Promise<boolean> => false,
  /** A tab is opening the document at `path`, whose file has `bytes`: goes on with its sharing if
   * that's paused. Returns the bytes everyone started from, for the tab to open instead of the file's:
   * the changes since follow once its editor is there. Null when it isn't shared. */
  goOn: async (_tabId: string, _path: string, _bytes: Uint8Array): Promise<Uint8Array | null> => null,
  /** Pauses the sharing `goOn` just went on with, when the tab can't have its document after all. */
  pause: (_tabId: string) => {},
  /** Before Writan quits: hands every document that's shared from here to someone in it, if they can
   * have it. Resolves once they do; null when there's nothing to wait for. */
  handOver: (): Promise<void> | null => null,
  /** The document at `path` was just closed and is on its way to someone else: resolves once it's there. */
  handedOver: (_path: string): Promise<void> | null => null,
  /** Goes on with a paused session in a tab of its own, without a file. The tab's id. */
  goOnApart: async (_session: string): Promise<string | null> => null,
  /** Opens the copy kept here of a document someone else shares, by its id in Shared with me, and
   * follows theirs again with what they haven't got yet. The tab's id; null when that can't be. */
  goOnKept: async (_id: string): Promise<string | null> => null,
  /** From launch on: opens copies of others' documents that have something to bring, though nobody has them open
   * (`Guests::leave` in src-tauri/src/collab/guests.rs). */
  bringLeft: async (): Promise<void> => {},
  /** The session a tab shares its document in, or for a guest's its document in Shared with me, and
   * whether what's kept of that on this computer has all of the document. Null when nothing is. */
  session: (_tabId: string): { id: string; all: boolean } | null => null,
  /** The paused session whose version a tab offers to open, as its file has something else in it. */
  offered: (_tabId: string): string | undefined => undefined,
  /** Such a guest's tab: has what the person sharing hasn't got yet on disk. */
  keepUnsent: async (_tabId: string): Promise<void> => {},
  /** Settles once such a tab has every change there was when it went on. */
  caughtUp: async (_tabId: string): Promise<void> => {},
}

/** An unsaved document crash recovery kept (see lib/recovery.ts). */
export interface RecoveredDoc {
  /** The tab it was in. */
  id: string
  kind: DocKind
  title: string
  path: string | null
  /** Null for a file on a server, which must have no copy here. */
  bytes: Uint8Array | null
  /** It's a file on a server: the edits are `delta` and then `ops`, on the server's version `base`. */
  server?: boolean
  /** Edits as a delta on version `base`. Missing when `ops` are all of them. */
  delta?: Uint8Array
  /** What `delta` and `ops` are encrypted with, for a file on a server (lib/serverKeys.ts). */
  key?: string
  /** Digest of the file as that tab last read or wrote it, to tell whether it changed since. */
  base: string | null
  /** The older format that file is in: `bytes` are converted. */
  importedFrom?: OldFormat
  /** Where the tab was in the tab bar. */
  index: number
  savedAt: number
  /** It's a copy of a document someone else shares, which it doesn't follow any more once it's reopened. */
  guest?: boolean
  /** Generation token matching this base snapshot to its WAL entries in `writan-recovery-wal`. */
  walGen?: string
  /** Sequential WAL delta ops recorded after `bytes` (not stored on the base `docs` row). */
  ops?: (string | Uint8Array)[]
  /** What was still being typed (`openEntry`), encrypted like `ops`. */
  entry?: string | Uint8Array
  /** The session it was shared in, or a guest's document in Shared with me, when what's kept of that on
   * this computer had all of this but `entry` (`collabHooks.session`). */
  session?: string
}

/** Crash recovery plugs in here (see lib/recovery.ts); until it does, nothing is kept. */
export const recoveryHooks = {
  /** A tab's document just changed. */
  edited: (_tabId: string) => {},
  /** A recovered tab's document is back to the bytes it was recovered with. */
  unchanged: (_tabId: string) => {},
  /** A tab's document is in a session from now on, which a copy stored before that doesn't say. */
  shared: (_tabId: string) => {},
  /** Unsaved documents the last run left behind. */
  load: async (): Promise<RecoveredDoc[]> => [],
  /** The tab ids of everything that's stored, or null when that can't be read. */
  ids: async (): Promise<string[] | null> => null,
  /** Those documents are open again: [their old tab id, the tab now showing them]. */
  adopt: (_pairs: [string, string][]) => {},
  /** Leave a tab's stored edits for the next launch, whatever becomes of the tab. */
  keep: (_tabId: string) => {},
  /** One of the documents `load` gave is somewhere else too, so it doesn't have to be stored. With a tab, once
   * that's stored itself: what was being typed is in it, and nowhere else. */
  drop: (_id: string, _tabId?: string) => {},
  /** A server can be reached again. */
  online: (_server: string) => {},
}

/** Tabs from servers plug in here (see state/serverTabs.ts). */
export const serverHooks = {
  /** Whether the server a file is on is known to be out of reach. */
  away: (_path: string | null): boolean => false,
  /** A command for a file on a server failed, maybe because it can't be reached. */
  failed: (_path: string | null, _err: unknown) => {},
}

/** Digest of the file as a tab last read or wrote it; null if it has none. */
export async function diskDigest(tabId: string): Promise<string | null> {
  const known = disk.get(tabId)
  if (!known) return null
  if ('digest' in known) return known.digest
  const d = await digest(known.bytes)
  if (disk.get(tabId) === known) disk.set(tabId, { digest: d })
  return d
}

type Theme = 'dark' | 'light'
/** What the user chose: a fixed appearance, or whatever the system is set to. */
export type ThemeMode = Theme | 'system'

interface WorkspaceState {
  tabs: DocTab[]
  activeId: string
  /**
   * Split view: the tabs in the left and right panes, or null for one pane. The focused pane's
   * tab is `activeId`; commands (save, find, zoom) go to it.
   */
  split: [string, string] | null
  /** In split view each pane's sidebar and inspector start hidden; showing one only lasts while it's split. By tab id. */
  splitPanels: Record<string, { left: boolean; right: boolean }>
  recents: RecentFile[]
  closedPaths: string[]
  /** The appearance in use: `themeMode`, with 'system' resolved. */
  theme: Theme
  themeMode: ThemeMode
  leftOpen: Record<DocKind, boolean>
  rightOpen: Record<DocKind, boolean>
  /** Files are being dragged over the window. */
  dropHover: boolean
  /** What they'd go into there, if they wouldn't open. */
  dropInto: Element | null

  activate(id: string): void
  /** Show `id` beside the tab in front (a copy of it if they're the same), or leave split view with null. Word and PDF only. */
  splitWith(id: string | null): Promise<void>
  /** Drag the line between the panes: the left pane's share, 0.2–0.8. */
  setSplitRatio(ratio: number): void
  splitRatio: number
  activateOffset(delta: number): void
  activateIndex(index: number): void
  /** Move a tab-bar entry (a document, or a whole group of pictures) to `toIndex` among the entries. */
  moveTab(id: string, toIndex: number): void
  /** Move a picture to `toIndex` among its group's pictures. */
  moveInGroup(id: string, toIndex: number): void
  /** Close every picture in a group, asking about each unsaved one. False if one stays open. */
  closeGroup(group: string): Promise<boolean>
  openPaths(paths: string[], opts?: { lazyExcept?: string | null }): Promise<void>
  openFiles(files: platform.OpenedFile[]): void
  openDialog(): Promise<void>
  /**
   * Open bytes that aren't a file yet (a compiled PDF) as an unsaved tab of the kind
   * `name`'s extension says. Passing the id this returned last time reopens that tab instead
   * (from the top, under a new id), if it's still open and unchanged. `near`: the file the bytes
   * came from, and `from` the tab, when it was made from that. `password`: what that file has, for a copy of it. Returns the tab's id, or null if
   * Writan doesn't open the kind.
   */
  openUnsaved(bytes: Uint8Array, name: string, opts?: { replace?: string | null; near?: string | null; from?: string; password?: string }): string | null
  /**
   * Replace the bytes of a tab openUnsaved made, without switching to it. Returns false once the
   * tab is gone, or saved or edited (it's the user's now, so a rebuild must not overwrite it).
   */
  refreshUnsaved(id: string, bytes: Uint8Array): boolean
  /**
   * Open a picture from the document in tab `owner` as a tab of its own, with no file. Saving
   * it calls `write` with the edited picture instead of writing a file; `write` answers false
   * when the document no longer has the picture. Returns the new tab's id.
   */
  openPicture(owner: string, bytes: Uint8Array, name: string, write: (bytes: Uint8Array) => boolean): string
  /**
   * Load `bytes` into a tab's editor in place of what it has, keeping its file and unsaved
   * state: sharing starts everyone, the sharer too, from the same bytes. With `unsaved`, they
   * aren't what's on disk, so the tab stays unsaved even when undo takes it back to them (as for
   * `recovered`).
   */
  reloadBytes(id: string, bytes: Uint8Array, unsaved?: boolean): void
  /** Drop `tab.bytes` (and/or `recoveryOps`) once the editor has loaded the file into its own engine. */
  releaseTabBytes(id: string, loadId: number, opts?: { keepBytes?: boolean }): void
  newDocument(kind: DocKind): void
  markDirty(id: string, dirty: boolean): void
  /**
   * Save a tab. `to` saves to that path without asking. `quiet` throws on failure instead of
   * showing an error (autosave reports failures itself). `unasked`: its questions come up by
   * themselves (lib/dialogs.ts). `label` names this version in the
   * file's version history. `password` becomes the file's, with null for none. `onlyIf` is asked once saves already in progress are over, and
   * answers false to save nothing.
   */
  save(id?: string, opts?: { saveAs?: boolean; to?: string; quiet?: boolean; unasked?: boolean; label?: string; password?: string | null; onlyIf?: (tab: DocTab) => boolean }): Promise<boolean>
  /**
   * Calls a document `name`: the file `on` leads to, with every tab that has it, or a tab without a
   * file, by its id. The file keeps its extension. Fails with why, for the person, and then
   * everything has its old name.
   */
  rename(on: { path: string } | { tabId: string }, name: string): Promise<void>
  /**
   * Put an earlier version back: unsaved changes are saved first (so they're in the history
   * too), then the version is saved over the file, named `label`, and the tab reloads it.
   */
  restoreVersion(id: string, bytes: Uint8Array, label: string): Promise<boolean>
  /** Reload the file from disk (⌘R), asking first when that loses changes or stops sharing. */
  revert(id?: string): Promise<void>
  closeTab(id?: string): Promise<boolean>
  closeAll(): Promise<boolean>
  reopenClosed(): Promise<void>
  /** Open a second, independent tab on the same file (e.g. a textbook's questions and answers side by side). */
  duplicateTab(id?: string): Promise<void>
  closeOthers(id: string): Promise<void>
  /** Takes a file off the recent files, or every file opened from a folder. */
  removeRecent(path: string): void
  clearRecents(): void
  /** Show or hide a kind's sidebar; in split view only that pane's (`tabId`, or the focused one). */
  toggleLeft(kind?: DocKind, tabId?: string): void
  toggleRight(kind?: DocKind, tabId?: string): void
  /** Switch between light and dark (⇧⌘L): a fixed choice from then on. */
  setTheme(theme: Theme): void
  setThemeMode(mode: ThemeMode): void
  setDropHover(on: boolean, into?: Element | null): void
}

const STORAGE = {
  recents: 'workspace.recents',
  session: 'workspace.session',
  theme: 'workspace.theme',
  themeMode: 'workspace.themeMode',
  panels: 'workspace.panels',
}

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key)
    return raw ? (JSON.parse(raw) as T) : fallback
  } catch {
    return fallback
  }
}

/** Recents from the last session, without kinds this build no longer opens. */
function loadRecents(): RecentFile[] {
  const saved = load<RecentFile[]>(STORAGE.recents, [])
  if (!Array.isArray(saved)) return []
  const recents = saved.filter((r) => r && typeof r.kind === 'string' && isKnownKind(r.kind))
  if (recents.length !== saved.length) localStorage.setItem(STORAGE.recents, JSON.stringify(recents))
  return recents
}

const defaultPanels = {
  left: Object.fromEntries(Object.values(KINDS).map((k) => [k.id, k.panels.left])) as Record<DocKind, boolean>,
  right: Object.fromEntries(Object.values(KINDS).map((k) => [k.id, k.panels.right])) as Record<DocKind, boolean>,
}

const savedPanels = load<Partial<typeof defaultPanels>>(STORAGE.panels, {})
// Kinds added since the panels were last saved take their defaults.
const initialPanels = {
  left: { ...defaultPanels.left, ...savedPanels.left },
  right: { ...defaultPanels.right, ...savedPanels.right },
}
const systemTheme = (): Theme => (typeof matchMedia !== 'undefined' && matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark')

/** An earlier build stored only a fixed light or dark; with nothing stored, follow the system. */
function loadThemeMode(): ThemeMode {
  const mode = load<unknown>(STORAGE.themeMode, null)
  if (mode === 'light' || mode === 'dark' || mode === 'system') return mode
  const old = load<unknown>(STORAGE.theme, null)
  return old === 'light' || old === 'dark' ? old : 'system'
}
const initialThemeMode = loadThemeMode()

export const newId = () => Math.random().toString(36).slice(2, 10)

/**
 * Asks about a tab's unsaved changes, before it closes or Writan quits, and saves them if that's
 * the answer. False when the tab has to stay. Someone else's shared document can only be saved as a
 * copy, which leaves the tab as it was.
 */
export async function savedOrDiscarded(tabId: string): Promise<boolean> {
  const { tabs, save } = useWorkspace.getState()
  const title = tabs.find((t) => t.id === tabId)?.title ?? ''
  const host = collabHooks.keeper(tabId)
  if (host !== null) {
    await collabHooks.keepUnsent(tabId)
    // Nothing is lost, only late.
    if (collabHooks.session(tabId)?.all && !getEditor(tabId)?.refuses?.()) {
      return platform.confirmDialog(`Writan keeps them. They go when you open “${title}” from Shared with me while ${host} has it open.`, { title: `Close before ${host} has your last changes?`, okLabel: 'Close' })
    }
  }
  const choice = await (host === null ? platform.askSaveChanges(title, !collabHooks.pauses(tabId) ? undefined : tabs.find((t) => t.id === tabId)?.path ? 'file' : 'no file') : platform.askSaveCopy(title, host, !!getEditor(tabId)?.refuses?.()))
  if (choice !== 'save') return choice === 'discard'
  if (host !== null) return save(tabId, { saveAs: true })
  return (await save(tabId)) && !useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty
}

/** After a file was written: says so when it doesn't have what's being typed (`refuses`). */
export async function sayLeftOut(tabId: string): Promise<void> {
  if (getEditor(tabId)?.refuses?.()) await platform.showMessage('The cell you’re typing in doesn’t allow that value, so the file doesn’t have it. It’s still in the cell: change it, then save again.', 'One value wasn’t saved')
}

export const useWorkspace = create<WorkspaceState>((set, get) => {
  const activeDoc = (id?: string) => {
    const tabId = id ?? get().activeId
    return get().tabs.find((t) => t.id === tabId)
  }

  /** `opened` when someone opened them just now, rather than saved them or got them back at launch:
   * only that changes whether a file counts as opened from a folder. */
  const addRecents = (items: { path: string; kind: DocKind }[], opened = false) => {
    const valid = items.filter((item) => !item.path.startsWith('browser:'))
    if (!valid.length) return
    let recents = get().recents
    const folders = new Set<string>()
    const now = Date.now()
    for (const item of valid) {
      const had = recents.find((r) => r.path === item.path)
      const folder = had && !opened ? had.folder : openFolderOf(item.path)
      if (folder) folders.add(folder)
      recents = [{ path: item.path, kind: item.kind, openedAt: now, folder }, ...recents.filter((r) => r !== had)]
    }
    // Counted apart, so going through a folder doesn't push out the files Home lists.
    const room = { own: 30, inFolder: 30 }
    const kept = recents.filter((r) => room[r.folder ? 'inFolder' : 'own']-- > 0)
    forgetPreviews(recents.filter((r) => !kept.includes(r)).map((r) => r.path))
    set({ recents: kept })
    localStorage.setItem(STORAGE.recents, JSON.stringify(kept))
    // A folder stands for its files on Home, so it's as recent as they are.
    for (const folder of folders) useFolder.getState().used(folder)
  }

  const addRecent = (path: string, kind: DocKind) => addRecents([{ path, kind }])

  const addTabs = (newTabs: DocTab[], activateLast = true) => {
    if (!newTabs.length) return
    const { tabs, activeId } = get()
    // Open next to the current tab, like a browser: after its whole group, which stays together.
    const group = tabs.find((t) => t.id === activeId)?.group
    const at = group ? tabs.findLastIndex((t) => t.group === group) : tabs.findIndex((t) => t.id === activeId)
    const next = [...tabs]
    next.splice(at === -1 ? tabs.length : at + 1, 0, ...newTabs)
    const lastId = newTabs[newTabs.length - 1].id
    set({ tabs: next })
    if (activateLast) get().activate(lastId)
  }

  const addTab = (tab: DocTab) => addTabs([tab])

  /** In split view, show or hide one pane's panel. False when not split, for the normal toggle. */
  const toggleSplitPanel = (side: 'left' | 'right', tabId = get().activeId) => {
    const { split, splitPanels } = get()
    if (!split?.includes(tabId)) return false
    const now = splitPanels[tabId] ?? { left: false, right: false }
    set({ splitPanels: { ...splitPanels, [tabId]: { ...now, [side]: !now[side] } } })
    return true
  }

  return {
    tabs: [],
    activeId: HOME_TAB_ID,
    split: null,
    splitPanels: {},
    splitRatio: 0.5,
    recents: loadRecents(),
    closedPaths: [],
    theme: initialThemeMode === 'system' ? systemTheme() : initialThemeMode,
    themeMode: initialThemeMode,
    leftOpen: initialPanels.left,
    rightOpen: initialPanels.right,
    dropHover: false,
    dropInto: null,

    activate: (id) => {
      const { split, activeId, tabs } = get()
      const target = tabs.find((t) => t.id === id)
      if (target?.deferred) void ensureTabLoaded(id)
      if (target?.group) lastInGroup.set(target.group, id)
      // In split view another Word or PDF tab takes the focused pane's place; anything else leaves split view.
      if (split && !split.includes(id)) {
        const kind = tabs.find((t) => t.id === id)?.kind
        if (!kind || !SPLIT_KINDS.has(kind)) set({ split: null, splitPanels: {} })
        else set({ split: split[0] === activeId ? [id, split[1]] : [split[0], id] })
      }
      set({ activeId: id })
    },

    splitWith: async (id) => {
      const { activeId, tabs } = get()
      const kindOf = (tabId: string) => tabs.find((t) => t.id === tabId)?.kind
      if (id === null || activeId === HOME_TAB_ID || !SPLIT_KINDS.has(kindOf(activeId)!) || (id !== activeId && !SPLIT_KINDS.has(kindOf(id)!))) {
        set({ split: null, splitPanels: {} })
        return
      }
      let other = id
      if (other === activeId) {
        // The same document twice: an independent copy, so each side scrolls on its own.
        await get().duplicateTab(activeId)
        other = get().activeId
        set({ activeId })
      } else {
        const otherTab = tabs.find((t) => t.id === other)
        if (!otherTab) return
        if (otherTab.deferred) void ensureTabLoaded(other)
      }
      set({ split: [activeId, other], activeId: other, splitPanels: {} })
      track('feature_used', { feature: 'split_view', kind: usageKind(kindOf(activeId)) })
    },

    setSplitRatio: (ratio) => set({ splitRatio: Math.min(0.8, Math.max(0.2, ratio)) }),

    activateOffset: (delta) => {
      const { tabs, activeId } = get()
      const ids = [HOME_TAB_ID, ...stripEntries(tabs, activeId).map((e) => e.id)]
      const i = ids.indexOf(activeId)
      get().activate(ids[(i + delta + ids.length) % ids.length])
    },

    activateIndex: (index) => {
      const { tabs, activeId } = get()
      const ids = [HOME_TAB_ID, ...stripEntries(tabs, activeId).map((e) => e.id)]
      // ⌘9 always jumps to the last tab, as in Safari.
      const id = index >= 8 ? ids[ids.length - 1] : ids[index]
      if (id) get().activate(id)
    },

    moveTab: (id, toIndex) => {
      const entries = stripEntries(get().tabs, get().activeId)
      const from = entries.findIndex((e) => e.members.some((t) => t.id === id))
      if (from === -1) return
      const [entry] = entries.splice(from, 1)
      entries.splice(Math.max(0, Math.min(toIndex, entries.length)), 0, entry)
      set({ tabs: entries.flatMap((e) => e.members) })
    },

    moveInGroup: (id, toIndex) => {
      const tabs = [...get().tabs]
      const group = tabs.find((t) => t.id === id)?.group
      if (!group) return
      const slots = tabs.flatMap((t, i) => (t.group === group ? [i] : []))
      const members = slots.map((i) => tabs[i])
      const from = members.findIndex((t) => t.id === id)
      const to = Math.max(0, Math.min(toIndex, members.length - 1))
      if (from === to) return
      const [moved] = members.splice(from, 1)
      members.splice(to, 0, moved)
      slots.forEach((slot, i) => (tabs[slot] = members[i]))
      set({ tabs })
    },

    closeGroup: async (group) => {
      // Unsaved pictures first: Cancel on the first one's question leaves the whole group open.
      // Among saved pictures, close the active one last so we don't open viewers and
      // start previews for pictures we're about to close.
      const { tabs, activeId } = get()
      const order = (t: DocTab) => t.dirty ? 0 : t.id === activeId ? 2 : 1
      for (const tab of groupMembers(tabs, group).sort((a, b) => order(a) - order(b))) {
        if (!(await get().closeTab(tab.id))) return false
      }
      lastInGroup.delete(group)
      return true
    },

    openPaths: async (paths, opts) => {
      const started = openClock()
      const failures: string[] = []
      const toRead: { path: string; kind: DocKind }[] = []
      const needLatex: string[] = []
      const deferInactive = opts?.lazyExcept !== undefined
      for (const path of paths) {
        const existing = get().tabs.find((t) => t.path === path)
        if (existing) {
          get().activate(existing.id)
          if (!deferInactive) addRecents([{ path, kind: existing.kind }], true)
          continue
        }
        const kind = kindFromPath(path)
        // A folder (dropped on the window, from Finder or the command line) opens in the sidebar.
        const folder = !kind && (await platform.isDirectory(path).catch((err) => void failures.push(saveError(err))))
        if (folder === undefined) continue
        if (folder) {
          useFolder.getState().open(path)
          continue
        }
        if (!kind) {
          openFailed(path, null, 'unsupported')
          failures.push(`“${platform.basename(path)}” isn't a file type Writan opens.`)
          continue
        }
        if (!kindEnabled(kind)) {
          if (!needLatex.includes(path)) needLatex.push(path)
          continue
        }
        if (toRead.some((t) => t.path === path)) continue
        toRead.push({ path, kind })
      }
      // Start loading the editor + engine for the tab that will appear in front right away,
      // overlapping it with disk reads (without touching deferred background tabs' formats).
      const activeToRead = deferInactive
        ? toRead.find((t) => t.path === opts.lazyExcept)
        : toRead.filter((t) => t.kind === 'image').length >= 2
          ? toRead.find((t) => t.kind === 'image')
          : toRead[toRead.length - 1]
      const activeCold = activeToRead ? isEngineCold(activeToRead.kind) : undefined
      if (activeToRead) warmEditor(activeToRead.kind)
      // Files are read at the same time rather than one after another: a restored session reads
      // only its active tab upfront and defers inactive ones until they are shown.
      const read = await Promise.all(
        toRead.map(async ({ path, kind }): Promise<DocTab | null> => {
          const title = stripExtension(platform.basename(path))
          // A restored tab from a server never holds up the others: its server may take a while, or be away.
          if (deferInactive && (path !== opts.lazyExcept || isServerPath(path))) {
            return { id: newId(), kind, title, path, bytes: null, deferred: true, loadId: 0, dirty: false }
          }
          try {
            await findKeptOut(path)
            if (!deferInactive && isTemplate(path)) return fromTemplate(path, kind, await platform.readFile(path))
            const [bytes, paused] = await Promise.all([platform.readFile(path, { hold: true }), OFFICE.has(kind) && collabHooks.paused(path)])
            const id = newId()
            // It goes on being shared before anyone can type in it (ensureTabLoaded).
            if (paused) return { id, kind, title, path, bytes: null, deferred: true, loadId: 0, dirty: false }
            await remember(id, bytes, false)
            return { id, kind, title, path, bytes, loadId: 0, dirty: false }
          } catch (err) {
            if (isOffline(err)) {
              serverHooks.failed(path, err)
              return { id: newId(), kind, title, path, fromTemplate: (!deferInactive && isTemplate(path)) || undefined, bytes: null, deferred: true, waiting: { state: 'offline', edits: false, message: saveError(err) }, loadId: 0, dirty: false }
            }
            openFailed(path, kind, 'read')
            failures.push(saveError(err))
            if (!(await platform.pathExists(path).catch(() => true))) get().removeRecent(path)
            return null
          }
        }),
      )
      const readOk = read.filter((t): t is DocTab => t !== null)
      // A restored session puts its groups back itself (`reopen`).
      const opened = deferInactive ? readOk : groupPictures(readOk)
      // Batch into one store update so multi-tab open and session restore don't trigger N renders.
      const toAdd: DocTab[] = []
      const recentsToAdd: { path: string; kind: DocKind }[] = []
      let existingToActivate: string | null = null
      const seenPaths = new Set(get().tabs.map((t) => t.path).filter((p): p is string => !!p))
      for (const tab of opened) {
        if (!tab.path) {
          toAdd.push(tab)
          recentsToAdd.push({ path: tab.near!, kind: tab.kind })
          continue
        }
        if (seenPaths.has(tab.path)) {
          disk.delete(tab.id)
          existingToActivate = get().tabs.find((t) => t.path === tab.path)?.id ?? existingToActivate
          continue
        }
        seenPaths.add(tab.path)
        toAdd.push(tab)
        recentsToAdd.push({ path: tab.path, kind: tab.kind })
      }
      if (toAdd.length) {
        addTabs(toAdd, false)
        // Pictures opened together start at the first one, as a PDF starts at its first page.
        if (!deferInactive) get().activate((toAdd.find((t) => t.group) ?? toAdd[toAdd.length - 1]).id)
        addRecents(recentsToAdd, !deferInactive)
        const { activeId } = get()
        for (const tab of toAdd) {
          // Its people wait for it, whether or not it's the one in front. A restored session's go on
          // in `goOnSharing`.
          if (tab.deferred && !tab.waiting && !deferInactive) wakeTab(tab.id)
          if (!tab.bytes) continue
          const background = deferInactive ? tab.path !== opts.lazyExcept : tab.id !== activeId
          openRead(tab.id, (tab.path ?? tab.near)!, tab.kind, tab.bytes.length, started, {
            source: deferInactive ? 'restore' : 'open',
            background,
            ...(activeToRead && tab.path === activeToRead.path ? { engineCold: activeCold } : {}),
          })
        }
      } else if (existingToActivate) {
        get().activate(existingToActivate)
      }
      if (failures.length) void platform.showError(failures.join('\n\n'), failures.length > 1 ? 'Some files couldn’t be opened' : 'Couldn’t open the file')
      if (needLatex.length) {
        if (await offerLatex(needLatex.map(platform.basename))) await get().openPaths(needLatex, opts)
      }
    },

    openFiles: (files) => {
      const needLatex = files.filter((f) => {
        const kind = kindFromPath(f.name)
        return kind && !kindEnabled(kind)
      })
      if (needLatex.length) {
        void offerLatex(needLatex.map((f) => f.name)).then((on) => on && get().openFiles(needLatex))
      }
      const toAdd: DocTab[] = []
      const recentsToAdd: { path: string; kind: DocKind }[] = []
      let existingToActivate: string | null = null
      const seenPaths = new Set(get().tabs.map((t) => t.path).filter((p): p is string => !!p))
      for (const file of files) {
        const kind = kindFromPath(file.name)
        if (!kind || !kindEnabled(kind)) continue
        if (seenPaths.has(file.path)) {
          existingToActivate = get().tabs.find((t) => t.path === file.path)?.id ?? existingToActivate
          continue
        }
        seenPaths.add(file.path)
        if (isTemplate(file.name)) toAdd.push(fromTemplate(file.path, kind, file.bytes))
        else toAdd.push({ id: newId(), kind, title: stripExtension(file.name), path: file.path, bytes: file.bytes, loadId: 0, dirty: false })
        recentsToAdd.push({ path: file.path, kind })
      }
      if (toAdd.length) {
        const grouped = groupPictures(toAdd)
        const activeTab = grouped.find((t) => t.group) ?? grouped[grouped.length - 1]
        warmEditor(activeTab.kind)
        addTabs(grouped, false)
        get().activate(activeTab.id)
        addRecents(recentsToAdd, true)
      } else if (existingToActivate) {
        get().activate(existingToActivate)
      }
    },

    openDialog: async () => {
      if (!platform.isTauri) return get().openFiles(await platform.pickFiles())
      // Documents open in tabs, a folder in the sidebar.
      await get().openPaths(await platform.pickPaths())
    },

    openUnsaved: (bytes, name, opts) => {
      const kind = kindFromPath(name)
      if (!kind || !kindEnabled(kind)) return null
      warmEditor(kind)
      const existing = opts?.replace ? get().tabs.find((t) => t.id === opts.replace && !t.path && !t.dirty && t.kind === kind) : undefined
      if (existing) {
        // Opening it again starts at the top, so it gets a new id: a viewer finds its old place by
        // tab id (refreshUnsaved keeps the id, so a rebuild stays where you were).
        const id = newId()
        copyKeptOut({ tab: opts?.from }, { tab: id })
        set({ tabs: get().tabs.map((t) => (t.id === existing.id ? { ...t, id, bytes, loadId: t.loadId + 1, near: opts?.near, password: opts?.password } : t)), activeId: id })
        return id
      }
      const id = newId()
      copyKeptOut({ tab: opts?.from }, { tab: id })
      addTab({ id, kind, title: stripExtension(name), path: null, bytes, loadId: 0, dirty: false, near: opts?.near, password: opts?.password })
      return id
    },

    openPicture: (owner, bytes, name, write) => {
      const kind = kindFromPath(name)!
      warmEditor(kind)
      const id = newId()
      pictureWriters.set(id, write)
      addTab({ id, kind, title: stripExtension(name), path: null, bytes, loadId: 0, dirty: false, embeddedIn: owner })
      return id
    },

    refreshUnsaved: (id, bytes) => {
      const tab = get().tabs.find((t) => t.id === id)
      if (!tab || tab.path || tab.dirty) return false
      set({ tabs: get().tabs.map((t) => (t.id === id ? { ...t, bytes, loadId: t.loadId + 1 } : t)) })
      return true
    },

    reloadBytes: (id, bytes, unsaved) => {
      set({ tabs: get().tabs.map((t) => (t.id === id ? { ...t, bytes, password: passwordFor(t, bytes), loadId: t.loadId + 1, ...(unsaved ? { dirty: true, recovered: true } : {}) } : t)) })
    },

    newDocument: (kind) => {
      // Kick off the editor + WASM engine before React commits the new tab.
      warmEditor(kind)
      // The first free name among the open tabs, so closing or saving an untitled one frees its number.
      const taken = new Set(get().tabs.filter((t) => t.kind === kind).map((t) => t.title))
      let n = 1
      while (taken.has(n === 1 ? KINDS[kind].untitled : `${KINDS[kind].untitled} ${n}`)) n++
      const title = n === 1 ? KINDS[kind].untitled : `${KINDS[kind].untitled} ${n}`
      addTab({ id: newId(), kind, title, path: null, bytes: null, loadId: 0, dirty: false })
      track('feature_used', { feature: 'new_document', kind: usageKind(kind) })
    },

    releaseTabBytes: (id, loadId, opts) => {
      const tab = get().tabs.find((t) => t.id === id)
      // Keep the JS buffer for unsaved in-memory tabs (no path on disk) or editors that keep
      // original bytes for signature-preserving saves (PDF).
      if (!tab || tab.loadId !== loadId) return
      const dropBytes = !opts?.keepBytes && tab.bytes !== null && !!tab.path
      const dropOps = !!tab.recoveryOps?.length
      if (!dropBytes && !dropOps) return
      set({
        tabs: get().tabs.map((t) =>
          t.id === id && t.loadId === loadId
            ? { ...t, importedFrom: convertedFrom(t) ?? undefined, ...(dropBytes ? { bytes: null } : {}), ...(dropOps ? { recoveryOps: undefined } : {}) }
            : t,
        ),
      })
    },

    markDirty: (id, dirty) => {
      const tab = get().tabs.find((t) => t.id === id)
      if (!tab) return
      if (tab.recovered && !dirty) {
        // Undone back to what was recovered: the kept copy must lose the undone edits too.
        recoveryHooks.unchanged(id)
        return
      }
      if (tab.dirty !== dirty) set({ tabs: get().tabs.map((t) => (t.id === id ? { ...t, dirty } : t)) })
      if (dirty) {
        edits.set(id, (edits.get(id) ?? 0) + 1)
        autosaveHooks.edited(id)
        recoveryHooks.edited(id)
        for (const listener of editListeners) listener(id)
      }
    },

    save: async (id, opts) => {
      const first = activeDoc(id)
      if (!first || !getEditor(first.id) || notBack(first)) return false
      if (pictureWriters.has(first.id) && !opts?.to) {
        // A picture out of a document goes back into it, or, with Save As, to a file of its own apart from the tab.
        while (saving.has(first.id)) await saving.get(first.id)
        // Errors are shown inside the job, so a save waiting behind it waits for the message too.
        const job = (async () => {
          try {
            const write = pictureWriters.get(first.id)
            const editor = getEditor(first.id)
            const tab = get().tabs.find((t) => t.id === first.id)
            if (!write || !editor || !tab) return false
            // Nothing new: putting the same picture back would only add an undo step to the document.
            if (!tab.dirty && !opts?.saveAs) return true
            editor.prepareSave?.()
            const editsBefore = edits.get(tab.id) ?? 0
            const bytes = await editor.getBytes()
            if (opts?.saveAs) return await platform.saveBytesAs(`${tab.title}.${sniffPicture(bytes) === 'jpeg' ? 'jpg' : 'png'}`, bytes, saveNear(tab), undefined, tab.id)
            // Closed while the picture was encoded.
            if (pictureWriters.get(tab.id) !== write) return false
            if (!write(bytes)) {
              const owner = get().tabs.find((t) => t.id === tab.embeddedIn)?.title
              throw new Error(owner ? `“${owner}” no longer has this picture.` : 'Its document is closed.')
            }
            if ((edits.get(tab.id) ?? 0) === editsBefore) {
              editor.markSaved?.()
              set({ tabs: get().tabs.map((t) => (t.id === tab.id ? { ...t, dirty: false } : t)) })
            }
            return true
          } catch (err) {
            if (opts?.quiet) throw err
            await platform.showError(saveError(err), `Couldn’t save “${first.title}”`)
            return false
          }
        })()
        saving.set(first.id, job.catch(() => {}))
        try {
          return await job
        } finally {
          saving.delete(first.id)
        }
      }
      const keeper = collabHooks.keeper(first.id)
      if (keeper !== null && !opts?.to && !opts?.onlyIf) {
        if (!opts?.saveAs) {
          const changes = collabHooks.offline(first.id) ? 'Your changes go to them once the connection is back' : 'Your changes are already with them'
          await platform.showMessage(
            `${keeper} has the file and saves it. ${changes}. To keep a copy of your own, use Save As.`,
            'Nothing to save here',
          )
          return false
        }
        // A copy of your own, apart from the tab, which goes on following theirs.
        const editor = getEditor(first.id)!
        editor.prepareSave?.()
        try {
          const copy = await ownCopy(await editor.getBytes(), KINDS[first.kind].extensions[0])
          const saved = await platform.saveBytesAs(`${first.title}.${copy.ext}`, copy.bytes, saveNear(first), undefined, first.id)
          if (saved) await sayLeftOut(first.id)
          return saved
        } catch (err) {
          await platform.showError(saveError(err), `Couldn’t save a copy of “${first.title}”`)
          return false
        }
      }
      while (saving.has(first.id)) await saving.get(first.id)
      // Register without another await, so a waiting save sees this tab's new path and editor.
      const job = (async () => {
        try {
          const tab = get().tabs.find((t) => t.id === first.id)
          const editor = getEditor(first.id)
          if (!tab || !editor || (opts?.onlyIf && !opts.onlyIf(tab))) return false
          let path = opts?.to ?? tab.path
          // One converted from an older format goes beside its file, without asking.
          // A picture without edits has nothing to put in another type.
          const old = path === tab.path && (tab.kind !== 'image' || tab.dirty) ? convertedFrom(tab) : null
          let beside = !!old && !opts?.saveAs
          // What the person typed was the older type's name, and nothing asked about a file that has the new one.
          let renamed = false
          const pick = async () => {
            const offered = tab.kind === 'image' ? pictureExtensions(tab) : await saveExtensions(tab.path, tab.bytes)
            const picked = await platform.pickSavePath(tab.title, tab.kind, saveNear(tab), offered)
            if (!picked) return null
            // A copy of a picture without edits keeps its type.
            if (tab.kind === 'image' && !tab.dirty && picked.toLowerCase().endsWith(`.${offered?.[0]}`)) return picked
            const typed = convertedFrom({ kind: tab.kind, path: picked, bytes: null })
            renamed = !!typed
            return typed ? newName(picked, typed) : picked
          }
          if (!path || opts?.saveAs) path = await pick()
          if (!path) return false
          if (beside && old) path = await freeName(path, old)
          let copyTo: string | null = null
          const password = opts?.password === undefined ? tab.password : (opts.password ?? undefined)
          const write = (savePath: string) => withSaveLock(savePath, async () => {
            editor.prepareSave?.()
            // Counted as a change before the save starts, or the tab would still seem unsaved after it.
            await editor.commitPending?.()
            await collabHooks.beforeSaving(tab.id)
            const editsBefore = edits.get(tab.id) ?? 0
            const revisionBefore = editor.getRevision?.()
            // An editor takes the bytes before its first await, so nothing comes between.
            const taking = editor.getBytes(savePath === tab.path ? undefined : savePath)
            const note = collabHooks.saving(tab.id)
            const bytes = await toWrite(await asFileType(await taking, savePath, savePath === tab.path), password)
            // Asked about the very bytes this writes: an edit can come at any moment before or after.
            const breaks = !!editor.breaksSignature?.(bytes)
            if (breaks && (await isOwnFile(tab, savePath))) {
              if (opts?.quiet) throw new platform.SaveConflict(`Saving makes the signature on “${tab.title}” invalid. Save it yourself to choose what to do.`)
              const choice = await platform.askBreakSignature(tab.title, opts?.unasked)
              if (choice === 'copy') copyTo = await platform.pickSavePath(`${tab.title} (edited)`, tab.kind, saveNear(tab))
              if (choice !== 'save') return false
            }
            const how: SaveOptions = { history: useSettings.getState().history, label: opts?.label, quiet: opts?.quiet, unasked: opts?.unasked }
            let saved: Saved | null
            if (savePath === tab.path && disk.has(tab.id)) {
              saved = await saveOver(tab, savePath, bytes, how, note)
              if (!saved) return false
            } else {
              if (renamed && savePath !== tab.path && (await platform.pathExists(savePath))) {
                const ok = await platform.confirmDialog(`“${platform.basename(savePath)}” already exists. Saving replaces it.`, { title: 'Replace file?', okLabel: 'Replace', danger: true })
                if (!ok) return false
              }
              // What's in a file it wasn't opened from isn't known.
              const written = await note?.(savePath, bytes, null)
              saved = { path: savePath, digest: await platform.writeFile(savePath, bytes, { hold: true, history: how.history, label: how.label, noClobber: beside }) }
              written?.()
            }
            const { path: savedPath, digest: writtenDigest } = saved
            if (breaks) editor.allowBrokenSignature?.()
            unconfirmed.delete(tab.id)
            if (typeof writtenDigest === 'string' && writtenDigest.length === 64) rememberDigest(tab.id, writtenDigest)
            else await remember(tab.id, bytes, true)
            const title = stripExtension(platform.basename(savedPath))
            const dirty = (edits.get(tab.id) ?? 0) !== editsBefore || editor.getRevision?.() !== revisionBefore || getEditor(tab.id) !== editor
            if (!dirty) editor.markSaved?.()
            set({ tabs: get().tabs.map((t) => (t.id === tab.id ? { ...t, path: savedPath, title, password, dirty, recovered: dirty && !!t.recovered, startsDirty: dirty ? t.startsDirty : undefined, importedFrom: undefined, ...(savedPath === t.path ? {} : { ...(t.kind === 'image' ? { bytes: null } : {}), savedFrom: beside && t.path ? platform.basename(t.path) : undefined }) } : t)) })
            addRecent(savedPath, tab.kind)
            previewHooks.saved(tab.id)
            track('document_saved', { kind: usageKind(tab.kind), autosave: !!opts?.quiet })
            recordSave(savedPath)
            return true
          })
          let saved: boolean
          for (let tries = 1; ; tries++) {
            try {
              saved = await write(path)
              break
            } catch (err) {
              if (!beside || !old || !tab.path) throw err
              // Another file took the name in the meantime: the next one.
              if (tries < 5 && (await platform.pathExists(path).catch(() => false))) {
                path = await freeName(tab.path, old)
                continue
              }
              // Its folder can't have the new file. Autosave reports that, and the next Save asks for another place.
              if (opts?.quiet || isOffline(err)) throw err
              const elsewhere = await pick()
              if (!elsewhere) return false
              beside = false
              path = elsewhere
            }
          }
          // Asked again if the copy would go over the signed file itself.
          for (let to: string | null; (to = copyTo); ) {
            copyTo = null
            saved = await write(to)
          }
          return saved
        } catch (err) {
          serverHooks.failed(first.path, err)
          if (opts?.quiet) throw err
          await platform.showError(saveError(err), `Couldn’t save “${first.title}”`, opts?.unasked)
          return false
        }
      })()
      saving.set(first.id, job.catch(() => {}))
      let saved: boolean
      try {
        saved = await job
      } finally {
        saving.delete(first.id)
      }
      if (saved && !opts?.quiet) await sayLeftOut(first.id)
      return saved
    },

    rename: async (on, name) => {
      const path = 'path' in on ? on.path : (get().tabs.find((t) => t.id === on.tabId)?.path ?? null)
      if (path === null) {
        if ('tabId' in on && name.trim()) set({ tabs: get().tabs.map((t) => (t.id === on.tabId ? { ...t, title: name.trim() } : t)) })
        return
      }
      const { folder, stem: old, ext } = splitName(path)
      // The extension isn't shown, but people type it.
      let stem = name.trim()
      if (ext && stem.toLowerCase().endsWith(ext.toLowerCase())) stem = stem.slice(0, -ext.length).trim()
      if (!stem || stem === old) return
      const to = `${folder}${stem}${ext}`
      const open = () => get().tabs.filter((t) => t.path === path)
      await collabHooks.handedOver(path)
      // Read under its old name first, or that would fail.
      await Promise.all(open().map((t) => pendingDeferredLoads.get(t.id)))
      // The server holds the version unsaved edits were made on by the file's name.
      if (isServerPath(path)) for (const t of open()) if (t.dirty && !(await get().save(t.id))) throw new Error('Save it first, then rename it.')
      if (!open().some((t) => collabHooks.moving(t.id)) && (await collabHooks.paused(path))) throw new Error('Its sharing is paused. Open it to go on sharing, then rename it from its tab.')
      while (open().some((t) => saving.has(t.id))) await Promise.all(open().map((t) => saving.get(t.id)))
      const tabs = open()
      // Registered without another await, so a save that comes now waits, and goes to the new name.
      const job = withSaveLock(path, async () => {
        const note = tabs.map((t) => collabHooks.moving(t.id)).find((n) => n)
        if (note === 'not yet') throw new Error('Its sharing isn’t ready. Save it, then try again.')
        const noted = await note?.(to)
        try {
          await platform.renameFile(path, `${stem}${ext}`)
        } catch (err) {
          await noted?.(false)
          throw err
        }
        await noted?.(true)
        // Another tab of the same file is called “Report (2)”.
        const title = (was: string) => (was.startsWith(old) && /^( \(\d+\))?$/.test(was.slice(old.length)) ? stem + was.slice(old.length) : stem)
        const recents = get().recents.map((r) => (r.path === path ? { ...r, path: to } : r))
        moveKeptOut(path, to)
        set({
          tabs: get().tabs.map((t) => (t.path === path ? { ...t, path: to, title: title(t.title) } : t.near === path ? { ...t, near: to } : t)),
          // One that was there before, and is gone.
          recents: recents.filter((r, i) => recents.findIndex((x) => x.path === r.path) === i),
          closedPaths: get().closedPaths.map((p) => (p === path ? to : p)),
        })
        localStorage.setItem(STORAGE.recents, JSON.stringify(get().recents))
        void import('../lib/previews/store').then((m) => m.movePreview(path, to)).catch(() => {})
        if (openFolderOf(to)) useFolder.getState().refresh()
      })
      for (const t of tabs) saving.set(t.id, job.catch(() => {}))
      try {
        await job
      } finally {
        for (const t of tabs) saving.delete(t.id)
      }
      // Shown for the first time while its file moved, so there was nothing to read.
      const { activeId, split } = get()
      for (const t of get().tabs) {
        if (t.path !== to || !t.deferred || !(t.id === activeId || split?.includes(t.id) || t.id in useWoken.getState())) continue
        await pendingDeferredLoads.get(t.id)
        void ensureTabLoaded(t.id)
      }
    },

    restoreVersion: async (id, bytes, label) => {
      const tab = get().tabs.find((t) => t.id === id)
      if (!tab?.path) return false
      if (tab.dirty && (!(await get().save(id)) || get().tabs.find((t) => t.id === id)?.dirty)) return false
      const { path } = tab
      while (saving.has(id)) await saving.get(id)
      const job = withSaveLock(path, async () => {
        // Keep both moved the tab to a new file, or more was typed: the version isn't for that.
        const now = get().tabs.find((t) => t.id === id)
        if (now?.path !== path || now.dirty) return false
        // Its password isn't typed yet, and a version from before it had one would leave it without.
        if (OFFICE.has(now.kind) && now.password === undefined && (await platform.pathExists(path)) && isProtected(await platform.readFile(path))) throw new Error(`“${now.title}” has a password. Type it in its tab, then restore the version.`)
        const editsBefore = edits.get(id)
        // The file can have had another type then, under another name.
        bytes = await asFileType(bytes, path)
        // The version may be from before the file had this password, or any.
        const file = await toWrite(bytes, now.password)
        const saved = await saveOver(now, path, file, { history: true, label })
        if (!saved) return false
        // More was typed while the version was written: that stays, unsaved, and saves over it later.
        if (edits.get(id) !== editsBefore) {
          await remember(id, file, true)
          return true
        }
        await remember(id, file, false)
        const title = saved.path === path ? now.title : stripExtension(platform.basename(saved.path))
        set({ tabs: get().tabs.map((t) => (t.id === id ? { ...t, path: saved.path, title, bytes, loadId: t.loadId + 1, dirty: false, recovered: false } : t)) })
        if (saved.path !== path) addRecent(saved.path, now.kind)
        return true
      })
      saving.set(id, job.catch(() => {}))
      try {
        return await job
      } catch (err) {
        await platform.showError(saveError(err), `Couldn’t save “${tab.title}”`)
        return false
      } finally {
        saving.delete(id)
      }
    },

    revert: async (id) => {
      const tab = activeDoc(id)
      if (!tab?.path) return
      if (tab.waiting) return (await import('./serverTabs')).retryWaiting(tab.id)
      // Loading other bytes ends the tab's sharing (session.ts, `attach`).
      const sharing = collabHooks.hosting(tab.id)
      if (tab.dirty || sharing) {
        const lost = tab.dirty ? ' Your unsaved changes will be lost.' : ''
        const message = sharing ? `Reload “${tab.title}” from disk? That stops sharing it with everyone.${lost}` : `Reload “${tab.title}” from disk?${lost}`
        const ok = await platform.confirmDialog(message, { okLabel: 'Reload', danger: true })
        if (!ok) return
      }
      try {
        const bytes = await platform.readFile(tab.path, { hold: true })
        await remember(tab.id, bytes, false)
        set({
          tabs: get().tabs.map((t) => (t.id === tab.id ? { ...t, bytes, password: passwordFor(t, bytes), recoveryOps: undefined, openEntry: undefined, loadId: t.loadId + 1, dirty: false, recovered: false, importedFrom: undefined } : t)),
        })
      } catch (err) {
        await platform.showError(saveError(err), `Couldn’t reload “${tab.title}”`)
      }
    },

    closeTab: async (id) => {
      const tabId = id ?? get().activeId
      if (tabId === HOME_TAB_ID) return true
      const tab = get().tabs.find((t) => t.id === tabId)
      if (!tab) return true
      // What's still being typed counts as a change, so it's saved or asked about too.
      await getEditor(tabId)?.commitPending?.()
      // Pictures opened out of this document close first: saving one puts it back in.
      for (const picture of get().tabs.filter((t) => t.embeddedIn === tabId)) {
        if (!(await get().closeTab(picture.id))) return false
      }
      // Autosaved tabs close without asking once their last changes are written. A tab following
      // someone else's shared document has nothing of its own to save once they have its changes.
      // (It waits even when nothing looks unsaved: an undo back to the start can still be on its way.)
      const goOnSharing = await collabHooks.collect(tab.id)
      const guest = collabHooks.keeper(tab.id) !== null
      const guestDone = guest && (await collabHooks.settled(tab.id))
      // A guest whose changes haven't gone is asked, whatever autosave would say.
      const ask = guest ? !guestDone : !!get().tabs.find((t) => t.id === tab.id)?.dirty && !(await autosaveHooks.flush(tab.id))
      if (ask && !guest && isServerPath(tab.path) && (tab.waiting || serverHooks.away(tab.path))) {
        if (!(await (await import('./serverTabs')).closeWithoutServer(tab.id))) return false
      } else if (ask) {
        get().activate(tab.id)
        const resume = autosaveHooks.hold(tab.id)
        if (!(await savedOrDiscarded(tab.id))) {
          resume()
          goOnSharing()
          return false
        }
      }
      previewHooks.closing(tabId)
      const { tabs, activeId, split } = get()
      const index = tabs.findIndex((t) => t.id === tabId)
      const remaining = tabs.filter((t) => t.id !== tabId)
      let nextActive = activeId
      if (split?.includes(tabId)) {
        // Closing one side of a split leaves the other.
        nextActive = split[0] === tabId ? split[1] : split[0]
        set({ split: null, splitPanels: {} })
      } else if (activeId === tabId) {
        // A picture closed out of a group leaves the next one in the group in front.
        const sameGroup = (t?: DocTab) => !!t && t.group === tab.group
        const inGroup = tab.group ? [remaining[index], remaining[index - 1]].find(sameGroup) : undefined
        const neighbour = inGroup ?? remaining[index] ?? remaining[index - 1]
        nextActive = neighbour?.id ?? HOME_TAB_ID
        // Into another group: its tab shows the picture last in front there.
        if (neighbour?.group && neighbour.group !== tab.group) {
          nextActive = stripEntries(remaining, HOME_TAB_ID).find((e) => e.group === neighbour.group)!.id
        }
        if (neighbour?.group) lastInGroup.set(neighbour.group, nextActive)
      }
      // Save from the close prompt may have just given an untitled document a path.
      const path = get().tabs.find((t) => t.id === tabId)?.path ?? tab.path
      const closedPaths = path ? [...get().closedPaths, path].slice(-20) : get().closedPaths
      edits.delete(tabId)
      disk.delete(tabId)
      unconfirmed.delete(tabId)
      compareTabs.delete(tabId)
      keptEdits.delete(tabId)
      pictureWriters.delete(tabId)
      useWoken.setState((s) => {
        if (!(tabId in s)) return s
        const next = { ...s }
        delete next[tabId]
        return next
      })
      set({ tabs: remaining, activeId: nextActive, closedPaths })
      return true
    },

    closeAll: async () => {
      for (const tab of [...get().tabs]) {
        if (!(await get().closeTab(tab.id))) return false
      }
      return true
    },

    duplicateTab: async (id) => {
      const tab = activeDoc(id)
      if (!tab || tab.waiting) return
      try {
        // Unsaved edits come along (and the copy starts out unsaved too); otherwise read the file fresh.
        const fromEditor = tab.dirty || !tab.path || tab.path.startsWith('browser:')
        const editor = fromEditor ? getEditor(tab.id) : undefined
        const bytes = fromEditor ? ((await editor?.getBytes()) ?? tab.bytes) : await platform.readFile(tab.path!, { hold: true })
        const base = tab.title.replace(/ \(\d+\)$/, '')
        const copies = get().tabs.filter((t) => t.path === tab.path && t.path !== null).length
        const id = newId()
        // A copy read fresh starts from what's on disk now; one with unsaved edits, from what the original last read.
        if (!fromEditor && bytes) await remember(id, bytes, false)
        else if (disk.has(tab.id)) disk.set(id, disk.get(tab.id)!)
        copyKeptOut({ tab: tab.id }, { tab: id })
        // A copy of a picture in a group is a tab of its own.
        addTab({
          ...tab,
          id,
          title: tab.path ? `${base} (${copies + 1})` : `${base} copy`,
          bytes,
          password: fromEditor || !bytes ? tab.password : passwordFor(tab, bytes),
          recoveryOps: editor || !fromEditor ? undefined : tab.recoveryOps,
          startsDirty: fromEditor && tab.dirty ? true : undefined,
          deferred: false,
          loadId: 0,
          dirty: tab.dirty,
          group: undefined,
          // A copy of a picture out of a document is a picture of its own, but it still came from there.
          embeddedIn: undefined,
          unkept: tab.unkept || (!!tab.embeddedIn && get().tabs.find((t) => t.id === tab.embeddedIn)?.password !== undefined) || undefined,
          near: tab.path ? undefined : saveNear(tab),
        })
      } catch (err) {
        await platform.showError(saveError(err), `Couldn’t duplicate “${tab.title}”`)
      }
    },

    closeOthers: async (id) => {
      // A picture in a group keeps its whole group.
      const { group, embeddedIn } = get().tabs.find((t) => t.id === id) ?? {}
      // A picture out of a document keeps the document it goes back to.
      for (const tab of get().tabs.filter((t) => t.id !== id && t.id !== embeddedIn && (!group || t.group !== group))) {
        if (!(await get().closeTab(tab.id))) return
      }
      set({ activeId: id, split: null, splitPanels: {} })
    },

    reopenClosed: async () => {
      const closedPaths = [...get().closedPaths]
      const path = closedPaths.pop()
      set({ closedPaths })
      if (path) await get().openPaths([path])
    },

    removeRecent: (path) => {
      const gone = get().recents.filter((r) => r.path === path || r.folder === path)
      const recents = get().recents.filter((r) => !gone.includes(r))
      set({ recents })
      localStorage.setItem(STORAGE.recents, JSON.stringify(recents))
      forgetPreviews(gone.map((r) => r.path))
    },

    clearRecents: () => {
      forgetPreviews(null)
      set({ recents: [], closedPaths: [] })
      localStorage.setItem(STORAGE.recents, '[]')
      useFolder.getState().pruneRecent()
    },

    toggleLeft: (kind, tabId) => {
      if (toggleSplitPanel('left', tabId)) return
      const k = kind ?? activeDoc()?.kind
      if (!k) return
      if (showHidden('left', tabId ?? get().activeId)) return
      set({ leftOpen: { ...get().leftOpen, [k]: !get().leftOpen[k] } })
      persistPanels()
    },

    toggleRight: (kind, tabId) => {
      if (toggleSplitPanel('right', tabId)) return
      const k = kind ?? activeDoc()?.kind
      if (!k) return
      if (showHidden('right', tabId ?? get().activeId)) return
      set({ rightOpen: { ...get().rightOpen, [k]: !get().rightOpen[k] } })
      persistPanels()
    },

    setTheme: (theme) => get().setThemeMode(theme),

    setThemeMode: (mode) => {
      set({ themeMode: mode, theme: mode === 'system' ? systemTheme() : mode })
      localStorage.setItem(STORAGE.themeMode, JSON.stringify(mode))
    },

    setDropHover: (dropHover, into) => set({ dropHover, dropInto: into ?? null }),
  }
})

// While the mode is 'system', the app follows the system as it changes.
if (typeof matchMedia !== 'undefined') {
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => {
    const { themeMode } = useWorkspace.getState()
    if (themeMode === 'system') useWorkspace.setState({ theme: systemTheme() })
  })
}

/** LaTeX files opened while LaTeX is off: offers to turn it on. Resolves to whether it's on now. */
function offerLatex(names: string[]): Promise<boolean> {
  // Files opened while it's asking go by the same answer.
  return (offering ??= ask().finally(() => (offering = null)))
  async function ask() {
    const what = names.length === 1 ? `“${names[0]}” is a LaTeX document` : `${names.length} files are LaTeX documents`
    const ok = await platform.confirmDialog(`${what}, and LaTeX is off. Turn it on?`, { okLabel: 'Turn on', kind: 'info' })
    if (ok) turnOnLatex()
    return ok
  }
}
let offering: Promise<boolean> | null = null

function persistPanels() {
  const { leftOpen, rightOpen } = useWorkspace.getState()
  localStorage.setItem(STORAGE.panels, JSON.stringify({ left: leftOpen, right: rightOpen }))
}

/** The session a tab's document is shared in, or can go on in, for finding it again. */
export const sessionOf = (tabId: string) => collabHooks.session(tabId)?.id ?? collabHooks.offered(tabId)

// Before anything else hears of a tab, so that no agent gets in first.
useWorkspace.subscribe((s, prev) => s.tabs !== prev.tabs && followTabs(s.tabs, prev.tabs, sessionOf))

interface Session {
  /** Tells sessions apart, so a quit can say which one it closed (lib/quitMark.ts). */
  id?: string
  paths: string[]
  /** The active tab's file. */
  active: string | null
  /** The active tab's id, which finds it among recovered untitled documents. */
  activeTab?: string
  /** Pictures opened together, by their files, so they reopen as one tab. */
  groups?: string[][]
  /** Split view: each side's file, and its tab id for an untitled document crash recovery brings back. */
  split?: { paths: [string | null, string | null]; tabs: [string, string]; ratio: number }
}

// Read once at startup, before anything can overwrite it.
const initialSession = load<Session>(STORAGE.session, { paths: [], active: null })
let sessionId = initialSession.id ?? newId()
let sessionRestored = false

/**
 * Forget files and folders last opened longer ago than Settings › General allows (1, 3, 7 or 30
 * days). Runs at launch, every hour and when the setting changes.
 */
export function pruneRecents() {
  const before = Date.now() - useSettings.getState().recentDays * 86_400_000
  const ws = useWorkspace.getState()
  const recents = ws.recents.filter((r) => r.openedAt >= before)
  if (recents.length !== ws.recents.length) {
    forgetPreviews(ws.recents.filter((r) => r.openedAt < before).map((r) => r.path))
    useWorkspace.setState({ recents })
    localStorage.setItem(STORAGE.recents, JSON.stringify(recents))
  }
  useFolder.getState().pruneRecent(before)
}

let lastPersistedSession: string | null = null
/** Remember which files are open, for the launch after a crash, a reload or an update's restart. */
export function persistSession() {
  if (!sessionRestored || quitting) return
  const { tabs, activeId, split, splitRatio } = useWorkspace.getState()
  const saved = (path: string | null | undefined) => (path && !path.startsWith('browser:') ? path : null)
  // One still waiting to be made from its template would reopen as the template itself.
  const paths = tabs.flatMap((t) => (t.fromTemplate && t.waiting ? [] : (saved(t.path) ?? [])))
  const front = tabs.find((t) => t.id === activeId)
  const active = front?.fromTemplate && front.waiting ? null : (front?.path ?? null)
  const groups = [...new Set(tabs.map((t) => t.group).filter((g): g is string => !!g))]
    .map((g) => groupMembers(tabs, g).flatMap((t) => saved(t.path) ?? []))
    .filter((paths) => paths.length)
  const sides = split?.map((id) => saved(tabs.find((t) => t.id === id)?.path)) as [string | null, string | null] | undefined
  const session: Session = {
    id: sessionId,
    paths,
    active,
    activeTab: activeId,
    ...(groups.length ? { groups } : {}),
    ...(split && sides ? { split: { paths: sides, tabs: split, ratio: splitRatio } } : {}),
  }
  const serialized = JSON.stringify(session)
  if (serialized === lastPersistedSession) return
  lastPersistedSession = serialized
  localStorage.setItem(STORAGE.session, serialized)
}

let quitting = false
/** Quitting closes the folder and every tab for the next launch, also while the last ones are still
 * being restored. Once this resolves, Writan can go. */
export async function closeOnQuit() {
  quitting = true
  lastPersistedSession = null
  // The folder first: the next launch looks for the quit's mark only when the session is still there.
  closeFolderOnQuit(true)
  localStorage.setItem(STORAGE.session, JSON.stringify({ paths: [], active: null } satisfies Session))
  await markQuit(sessionId).catch((err) => console.error('Failed to mark the quit:', err))
}

/** Quitting failed, so it's all remembered again. */
export function reopenAfterQuit() {
  quitting = false
  void markQuit(null).catch(() => {})
  closeFolderOnQuit(false)
  if (sessionRestored) persistSession()
  else localStorage.setItem(STORAGE.session, JSON.stringify(initialSession))
}

/** The session to restore: none when quitting closed it. */
async function lastSession(): Promise<Session> {
  const { id } = initialSession
  if (!id || (await lastQuit().catch(() => undefined)) !== id) return initialSession
  sessionId = newId()
  useFolder.getState().close()
  return { paths: [], active: null }
}

export async function restoreSession() {
  const session = await lastSession()
  try {
    await reopen(session)
  } finally {
    try {
      const recovered = await recover(session)
      await restoreSplit(session, recovered)
    } finally {
      sessionRestored = true
      persistSession()
    }
  }
}

async function reopen(session: Session) {
  if (!session.paths.length) return
  // A kind this build no longer has (one that was removed) is left out, with no error.
  const known = session.paths.filter((path) => kindFromPath(path))
  // Asking a server can take a while, or not work at all. Its tabs find out when they're shown.
  const found = await Promise.all(known.map((path) => isServerPath(path) || platform.pathExists(path).catch(() => false)))
  const existing = known.filter((_, i) => found[i])
  const { openPaths } = useWorkspace.getState()
  // Open in order without moving focus around, reading only the active tab upfront.
  useWorkspace.setState({ activeId: HOME_TAB_ID })
  await openPaths(existing, { lazyExcept: session.active ?? null })
  const groups = Array.isArray(session.groups) ? session.groups : []
  if (groups.length) {
    const groupOf = new Map<string, string>()
    for (const paths of groups) {
      if (!Array.isArray(paths)) continue
      const id = newId()
      for (const path of paths) if (typeof path === 'string') groupOf.set(path, id)
    }
    useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.path && t.kind === 'image' && groupOf.has(t.path) ? { ...t, group: groupOf.get(t.path) } : t)) }))
  }
  const state = useWorkspace.getState()
  const active = state.tabs.find((t) => t.path === session.active)
  useWorkspace.setState({ activeId: active?.id ?? HOME_TAB_ID })
}

/**
 * Put back what the last run hadn't saved when it crashed or was reloaded: into the tab that
 * reopened its file, or a new unsaved tab where it was in the tab bar (also when its file is gone,
 * so it can be saved somewhere else).
 */
async function recover(session: Session): Promise<Map<string, string>> {
  const stored = await recoveryHooks.load()
  // Also those it couldn't bring back this time. When it can't say, they may all still be there.
  const ids = await recoveryHooks.ids()
  if (ids) pruneKeptOut([...ids, ...useWorkspace.getState().tabs.map((t) => t.id)])
  const docs = await goOnSharing(stored, session.activeTab)
  if (!docs.length) return new Map()
  const tabs = [...useWorkspace.getState().tabs]
  let activeId = useWorkspace.getState().activeId
  const pairs: [string, string][] = []
  for (const doc of docs) {
    // LaTeX is off, or the kind is gone: leave it stored for when it's back.
    if (!isKnownKind(doc.kind) || !kindEnabled(doc.kind)) continue
    const taken = new Set(pairs.map(([, id]) => id))
    // One that's shared again has everything its session's file has, and what recovery has instead
    // (`goOnSharing`) opens beside it.
    const shared = !!doc.path && tabs.some((t) => t.path === doc.path && collabHooks.session(t.id))
    const open = doc.path && !shared ? tabs.find((t) => t.path === doc.path && t.kind === doc.kind && !taken.has(t.id)) : undefined
    let tab: DocTab
    if (doc.server) {
      // The version the edits were made on has to come from the server first (loadKeptEdits).
      const waiting: WaitingFor = { state: 'connecting', edits: true }
      const shell = { kind: doc.kind, title: doc.title, path: doc.path, importedFrom: doc.importedFrom, bytes: null, deferred: true, waiting, dirty: true, recovered: true }
      tab = open ? { ...open, ...shell } : { ...shell, id: newId(), loadId: 0 }
      if (open) tabs[tabs.indexOf(open)] = tab
      else tabs.splice(Math.max(0, Math.min(doc.index, tabs.length)), 0, tab)
      keptEdits.set(tab.id, doc)
    } else if (open) {
      tab = { ...open, bytes: doc.bytes, importedFrom: doc.importedFrom, recoveryOps: doc.ops?.length ? (doc.ops as string[]) : undefined, openEntry: doc.entry as string | undefined, deferred: false, loadId: open.loadId + 1, dirty: true, recovered: true }
      tabs[tabs.indexOf(open)] = tab
    } else {
      const onDisk = !shared && !!doc.path && !doc.path.startsWith('browser:') && kindFromPath(doc.path) === doc.kind && (await platform.pathExists(doc.path).catch(() => false))
      tab = {
        id: newId(),
        kind: doc.kind,
        title: doc.guest || shared ? `${doc.title} (your copy)` : doc.title,
        path: onDisk ? doc.path : null,
        bytes: doc.bytes,
        importedFrom: onDisk ? doc.importedFrom : undefined,
        recoveryOps: doc.ops?.length ? (doc.ops as string[]) : undefined, openEntry: doc.entry as string | undefined,
        loadId: 0,
        dirty: true,
        recovered: true,
      }
      tabs.splice(Math.max(0, Math.min(doc.index, tabs.length)), 0, tab)
    }
    // A save then checks the file against what these changes started from, not what it is now.
    if (tab.path && doc.base) disk.set(tab.id, { digest: doc.base })
    else if (!tab.path) disk.delete(tab.id)
    copyKeptOut({ tab: doc.id }, { tab: tab.id })
    pairs.push([doc.id, tab.id])
    if (session.activeTab === doc.id) activeId = tab.id
  }
  if (!pairs.length) return new Map()
  useWorkspace.setState({ tabs, activeId })
  recoveryHooks.adopt(pairs)
  for (const [, id] of pairs) if (keptEdits.has(id)) void loadKeptEdits(id)
  return new Map(pairs)
}

/**
 * Goes on sharing the restored documents whose sharing the crash or the restart paused, seen or not:
 * their people wait for them. Returns the documents left to recover. What crash recovery has of a
 * shared one is in its session's file as well, unless it says otherwise (`RecoveredDoc.session`).
 */
async function goOnSharing(docs: RecoveredDoc[], wasActive: string | undefined): Promise<RecoveredDoc[]> {
  let { activeId } = useWorkspace.getState()
  const opened: string[] = []
  await Promise.all(
    useWorkspace.getState().tabs.map(async (tab) => {
      if (!tab.deferred || !tab.path || !OFFICE.has(tab.kind)) return
      const paused = await collabHooks.paused(tab.path)
      if (paused) wakeTab(tab.id)
      // The one in front is loading already, and by now its session may be going on instead of paused.
      await (paused ? ensureTabLoaded(tab.id) : pendingDeferredLoads.get(tab.id))
    }),
  )
  const left: RecoveredDoc[] = []
  for (const doc of docs) {
    const { session } = doc
    const at = () => useWorkspace.getState().tabs.find((t) => collabHooks.session(t.id)?.id === session)?.id
    // One without a file isn't found by it. The id of one in Shared with me has its owner's address in front.
    const goesOn = () => (session!.includes('/') ? collabHooks.goOnKept(session!) : collabHooks.goOnApart(session!))
    const tabId = session ? (at() ?? (doc.path ? undefined : await goesOn())) : undefined
    if (!tabId) {
      left.push(doc)
      continue
    }
    copyKeptOut({ tab: doc.id }, { tab: tabId })
    if (doc.id === wasActive) activeId = tabId
    if (!doc.path) opened.push(tabId)
    if (!doc.entry) recoveryHooks.drop(doc.id)
    // What was still being typed isn't in there. It's where it was once every change is.
    else
      void collabHooks.caughtUp(tabId).then(() => {
        useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => (t.id === tabId ? { ...t, openEntry: doc.entry as string, dirty: true } : t)) }))
        recoveryHooks.drop(doc.id, useWorkspace.getState().tabs.some((t) => t.id === tabId) ? tabId : undefined)
      })
  }
  // Each came to the front as it opened. After quitting, which closes the rest, the last one stays there.
  if (wasActive && opened.includes(useWorkspace.getState().activeId)) useWorkspace.setState({ activeId })
  return left
}

/** Put split view back, with the tab in front as one of its sides. `recovered` maps the last run's tab ids to the tabs recovery reopened. */
async function restoreSplit(session: Session, recovered: Map<string, string>) {
  const saved = session.split
  if (!saved || !Array.isArray(saved.paths) || !Array.isArray(saved.tabs)) return
  const { tabs, activeId } = useWorkspace.getState()
  let active = activeId
  // Sides recovery brought back first, so a side found by its file can't take one of theirs.
  const sides = [0, 1].map((i) => recovered.get(saved.tabs[i]))
  const taken = new Set(sides)
  for (const i of [0, 1]) {
    if (sides[i]) continue
    sides[i] = tabs.find((t) => saved.paths[i] && t.path === saved.paths[i] && !taken.has(t.id))?.id
    taken.add(sides[i])
  }
  const ofKind = (id: string | undefined) => !!id && SPLIT_KINDS.has(tabs.find((t) => t.id === id)!.kind)
  if (!sides.some((id) => id === activeId) || !sides.every((id) => !id || ofKind(id))) return
  // A file beside a copy of itself reopens as one tab: make the copy again, from the file.
  const missing = sides.indexOf(undefined)
  if (missing !== -1) {
    const other = sides[1 - missing]!
    const tab = tabs.find((t) => t.id === other)!
    // One from a server may not have loaded, and waiting for it would hold up the launch.
    if (!saved.paths[missing] || saved.paths[missing] !== tab.path || tab.dirty || isServerPath(tab.path)) return
    await useWorkspace.getState().duplicateTab(other)
    sides[missing] = useWorkspace.getState().activeId
    if (sides[missing] === other) return
    // The copy was the side in front.
    if (session.activeTab === saved.tabs[missing]) active = sides[missing]!
  }
  for (const id of sides) if (useWorkspace.getState().tabs.find((t) => t.id === id)?.deferred) void ensureTabLoaded(id!)
  const ratio = typeof saved.ratio === 'number' ? saved.ratio : 0.5
  useWorkspace.setState({ split: [sides[0]!, sides[1]!], splitPanels: {}, activeId: active })
  useWorkspace.getState().setSplitRatio(ratio)
}
