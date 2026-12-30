import { lazy, memo, Suspense, useEffect, useRef, useState } from 'react'
import type { PaletteItem } from './state/modals'
import {
  canSetPassword,
  showJoinDialog,
  showSharePanel,
  showVersionHistory,
  sourceItems,
  useConvertDialog,
  useNewFile,
  usePalette,
  usePasswordDialog,
  useSharePanel,
  useThemeEditor,
  useVersionHistory,
} from './state/modals'
import { Button, KindIcon } from './components/ui'
import { LazyBoundary } from './components/LazyBoundary'
import { resetNative, useArrivals, useCollab, useCollecting, useKept, useLost, usePausedOffers, useUndoLeft } from './collab/state'
import { canAsk, toggleAsk, useAsk } from './collab/agents/ask'
import { inOrder, useAgentsStatus } from './collab/agents/status'
import { Home } from './components/Home'
import { recentItems } from './components/paletteItems'
import { canShare } from './components/ShareButton'
import { startFolderPalette } from './lib/folderFiles'
import { canExportMarkdown, canIncludeInPdfBundle, targetsForKind } from './lib/convertMeta'
import { Dialogs } from './components/Dialogs'
import { NameDialog } from './components/NameDialog'
import { FloatingMenuHost } from './components/FloatingMenu'
import { TitleBar } from './components/TitleBar'
import { EditorSlot, loadEditor, OFFICE_KINDS } from './components/EditorSlot'
import type { DocKind } from './lib/kinds'
import { kindFromPath } from './lib/kinds'
import { engineKindOf, type EngineKind } from './engine/kind'
import { blurNonModalOverlay } from './lib/editorFocus'
import * as platform from './lib/platform'
import { flushAutosave, holdAutosave, startAutosave } from './lib/autosave'
import { isRemotePath, isServerPath, startRemote } from './lib/remote'
import { openFrom, useServersOn, watchForServers } from './state/servers'
import { useAi } from './state/ai'
import { installUpdateIfReady as installUpdate, openUpdatePanel, scheduleUpdateChecks as startUpdateChecks } from './state/update'
import { flushAnalytics, track } from './state/analytics'
import { kindOf } from './lib/analytics/events'
import { appLaunched, startAnalytics } from './lib/analytics/usage'
import { dimming, useFocus } from './state/focus'
import { chooseFolder, useFolder } from './state/folder'
import { useSettings } from './state/settings'
import { useRenderReport } from './state/renderReport'
import { useName } from './state/name'
import { useSetup } from './state/setup'
import { useTex } from './state/tex'
import { syncMenu } from './state/shortcuts'
import { listenForShortcuts } from './state/keyboard'
import type { DocTab } from './state/workspace'
import { closeOnQuit, collabHooks, getEditor, HOME_TAB_ID, persistSession, pruneRecents, reopenAfterQuit, restoreSession, savedOrDiscarded, SPLIT_KINDS, stripEntries, tabOpenedFrom, useWorkspace } from './state/workspace'
import { preloadable } from './lib/preloadable'

const CommandPalette = preloadable(() => import('./components/CommandPalette').then((m) => ({ default: m.CommandPalette })))
const OpenFrom = lazy(() => import('./components/OpenFrom').then((m) => ({ default: m.OpenFrom })))
const Servers = lazy(() => import('./components/Servers').then((m) => ({ default: m.Servers })))
const Explorer = preloadable(() => import('./components/Explorer').then((m) => ({ default: m.Explorer })))
const ThemeEditorHost = lazy(() => import('./components/ThemeEditor').then((m) => ({ default: m.ThemeEditorHost })))
const VersionHistory = preloadable(() => import('./components/VersionHistory').then((m) => ({ default: m.VersionHistory })))
const NewFilePicker = preloadable(() => import('./components/NewFile').then((m) => ({ default: m.NewFilePicker })))
const ConvertModal = preloadable(() => import('./components/ConvertDialog').then((m) => ({ default: m.ConvertModal })))
const TexInstall = lazy(() => import('./components/TexInstall').then((m) => ({ default: m.TexInstall })))
const TexRemove = lazy(() => import('./components/TexInstall').then((m) => ({ default: m.TexRemove })))
const JoinDialog = preloadable(() => import('./components/Share').then((m) => ({ default: m.JoinDialog })))
const PasswordDialog = lazy(() => import('./components/PasswordDialog').then((m) => ({ default: m.PasswordDialog })))
const RenderReportDialog = lazy(() => import('./components/RenderReportDialog').then((m) => ({ default: m.RenderReportDialog })))
const ImageSetSidebar = preloadable(() => import('./components/ImageSet').then((m) => ({ default: m.ImageSetSidebar })))
const FocusMode = preloadable(() => import('./components/FocusMode').then((m) => ({ default: m.FocusMode })))
const Collecting = lazy(() => import('./collab/Collecting').then((m) => ({ default: m.Collecting })))
const Arrivals = lazy(() => import('./collab/Arrivals').then((m) => ({ default: m.Arrivals })))
const AskLayer = lazy(() => import('./components/AskBox'))

let recoveryPromise: Promise<typeof import('./lib/recovery')> | null = null
const loadRecovery = () =>
  (recoveryPromise ??= import('./lib/recovery').catch((err) => {
    recoveryPromise = null
    throw err
  }))

/** Mounts Ask at the caret's box and notes only while there's one to show. */
function AskHost() {
  const shown = useAsk((s) => !!s.asking || Object.keys(s.asks).length > 0)
  if (!shown) return null
  return (
    <LazyBoundary>
      <AskLayer />
    </LazyBoundary>
  )
}

/** Mounts the corner arrivals/join-requests/lost-changes overlay only when there is something to show. */
function ArrivalsHost() {
  const hasArrivals = useArrivals((s) => s.length > 0)
  const hasWaiting = useCollab((s) => Object.values(s).some((x) => x.role === 'host' && (x.status === 'live' || x.status === 'connecting') && (x.waiting?.length ?? 0) > 0))
  const hasLost = useLost((s) => Object.values(s).some((l) => l.length > 0))
  const hasUndoLeft = useUndoLeft((s) => Object.keys(s).length > 0)
  const hasKept = useKept((s) => Object.keys(s).length > 0)
  if (!hasArrivals && !hasWaiting && !hasLost && !hasUndoLeft && !hasKept) return null
  return (
    <LazyBoundary>
      <Arrivals />
    </LazyBoundary>
  )
}

function CollectingHost() {
  const waiting = useCollecting((s) => Object.keys(s).length > 0)
  if (!waiting) return null
  return (
    <LazyBoundary>
      <Collecting />
    </LazyBoundary>
  )
}

type LinuxResizeDirection = 'East' | 'North' | 'NorthEast' | 'NorthWest' | 'South' | 'SouthEast' | 'SouthWest' | 'West'

const LINUX_RESIZE_EDGES: LinuxResizeDirection[] = ['North', 'East', 'South', 'West']
const LINUX_RESIZE_CORNERS: LinuxResizeDirection[] = ['NorthEast', 'SouthEast', 'SouthWest', 'NorthWest']

/** A frameless Linux window has no native border to grab. These few pixels ask GTK to resize it.
 * Not on Omarchy, where Hyprland sizes the tiles. */
function LinuxResizeHandles() {
  if (!platform.isTauri || !platform.isLinux || platform.isOmarchy) return null
  const start = (direction: LinuxResizeDirection) => (e: React.MouseEvent) => {
    e.preventDefault()
    void import('@tauri-apps/api/window').then(({ getCurrentWindow }) => getCurrentWindow().startResizeDragging(direction))
  }
  const handle = (direction: LinuxResizeDirection) => (
    <div key={direction} className={`linux-resize linux-resize-${direction.toLowerCase()}`} onMouseDown={start(direction)} />
  )
  return (
    <>
      {LINUX_RESIZE_EDGES.map(handle)}
      {LINUX_RESIZE_CORNERS.map(handle)}
    </>
  )
}

export type { EditorProps } from './components/EditorSlot'


/** The editor each format's engine module serves (CSV opens in the same editor as Excel). */
const ENGINE_EDITORS: Record<EngineKind, string> = { word: 'docx', slides: 'pptx', sheets: 'xlsx' }

/** The Office format of the last Office document in front, kept across launches for the warm-up. */
const LAST_OFFICE_KEY = 'workspace.lastOfficeEngine'

/** Records the Office format whenever an Office document comes to the front. Returns the unsubscribe. */
function trackLastOffice() {
  let last: EngineKind | null = null
  return useWorkspace.subscribe(({ tabs, activeId }) => {
    const active = tabs.find((t) => t.id === activeId)
    const kind = active ? engineKindOf(active.kind) : null
    if (!kind || kind === last) return
    last = kind
    try {
      localStorage.setItem(LAST_OFFICE_KEY, kind)
    } catch {
      /* storage unavailable: the warm-up falls back to the recent files */
    }
  })
}

function lastOffice(): string | null {
  try {
    return localStorage.getItem(LAST_OFFICE_KEY)
  } catch {
    return null
  }
}

/**
 * Warms the office editor and engine module the session most likely needs next, once the app is
 * idle. Each format's module is its own download (about 2.6 MB) and compile, so only one is
 * warmed; another format starts loading when its file is opened or hovered. The pick is the
 * format of the last Office document in front, if an open tab or recent file still has it, then
 * an open Office tab, then the most recent Office file. A session whose files are all Markdown or
 * text warms none, and a new install, with no files, warms Word's. Called after the startup opens
 * so it doesn't compete with them, and after expired recent files are pruned.
 */
function preloadOfficeEditors() {
  const idle = (f: () => void) => (typeof window.requestIdleCallback === 'function' ? window.requestIdleCallback(f, { timeout: 3000 }) : globalThis.setTimeout(f, 1500))
  const yieldStep = () => new Promise<void>((r) => globalThis.setTimeout(r, 0))
  idle(() => {
    const { tabs, recents } = useWorkspace.getState()
    // Session restore moves its tabs to the top of the recent files in tab order, so their order
    // says little; the remembered format decides when it is still around.
    const candidates: EngineKind[] = []
    for (const k of [...tabs.map((t) => t.kind), ...recents.slice(0, 12).map((r) => kindFromPath(r.path))]) {
      const engine = k ? engineKindOf(k) : null
      if (engine) candidates.push(engine)
    }
    const remembered = candidates.find((k) => k === lastOffice())
    let kind: EngineKind | null = remembered ?? candidates[0] ?? null
    // Nothing to go on (a new install): a first file is most often a Word document.
    if (!kind && !tabs.length && !recents.length) kind = 'word'
    if (!kind) return
    const warm = kind
    const noActiveOffice = () => {
      const { tabs, activeId } = useWorkspace.getState()
      return !tabs.some((t) => t.id === activeId && OFFICE_KINDS.has(t.kind))
    }
    void (async () => {
      await loadEditor(ENGINE_EDITORS[warm], { warmEngine: false }).catch(() => {})
      await yieldStep()
      // An office document on screen has loaded and compiled its module. Warming modules up now
      // would only hold up that document's first edits.
      if (!noActiveOffice()) return
      const m = await import('./engine/preload').catch(() => null)
      await m?.preloadEngine(warm, noActiveOffice).catch(() => {})
    })()
  })
}

const SettingsPanel = preloadable(() => import('./components/Settings'))
const SetupScreen = preloadable(() => import('./components/Setup'))


/**
 * Pictures opened together: a sidebar listing them and, beside it, the one in front in its own
 * viewer. Each keeps its editor while another is in front, so its unsaved changes stay.
 */
const ImageSet = memo(function ImageSet({ group, members, activeId }: { group: string; members: DocTab[]; activeId: string }) {
  const active = members.some((t) => t.id === activeId)
  // Its thumbnails read every picture: not before the group is first shown (a restored session).
  const [shown, setShown] = useState(active)
  if (active && !shown) setShown(true)
  return (
    <div className="view image-set" data-active={active} inert={!active}>
      {shown && <ImageSetSidebar group={group} members={members} activeId={activeId} />}
      <div className="image-set-views">
        {members.map((tab) => (
          <EditorSlot key={tab.id} tab={tab} active={tab.id === activeId} />
        ))}
      </div>
    </div>
  )
})

/** The line between split view's panes; drag to resize, double-click for half and half. */
function SplitDivider() {
  const ratio = useWorkspace((s) => s.splitRatio)
  return (
    <div
      className="split-divider"
      style={{ left: `${ratio * 100}%` }}
      onDoubleClick={() => useWorkspace.getState().setSplitRatio(0.5)}
      onPointerDown={(e) => {
        e.preventDefault()
        const el = e.currentTarget
        const views = el.parentElement!
        const box = views.getBoundingClientRect()
        el.setPointerCapture(e.pointerId)
        el.classList.add('dragging')
        let liveRatio = useWorkspace.getState().splitRatio
        let raf = 0
        const paint = () => {
          raf = 0
          const pct = `${liveRatio * 100}%`
          views.style.setProperty('--split', pct)
          el.style.left = pct
        }
        const move = (ev: PointerEvent) => {
          liveRatio = Math.max(0.2, Math.min(0.8, (ev.clientX - box.left) / box.width))
          if (!raf) raf = requestAnimationFrame(paint)
        }
        const up = () => {
          if (raf) {
            cancelAnimationFrame(raf)
            paint()
          }
          el.classList.remove('dragging')
          el.removeEventListener('pointermove', move)
          el.removeEventListener('pointerup', up)
          el.removeEventListener('pointercancel', up)
          useWorkspace.getState().setSplitRatio(liveRatio)
        }
        el.addEventListener('pointermove', move)
        el.addEventListener('pointerup', up)
        el.addEventListener('pointercancel', up)
      }}
    />
  )
}

/**
 * Above a document someone else shared, once they've stopped or while the connection is down: says
 * so and offers to save a copy. The tab stays open, with what was there. Once sharing is over it
 * goes when the document is saved somewhere.
 */
function SharingEnded() {
  const activeId = useWorkspace((s) => s.activeId)
  const saved = useWorkspace((s) => !!s.tabs.find((t) => t.id === activeId)?.path)
  const share = useCollab((s) => s[activeId])
  // Only a lost connection has a message while it's connecting.
  if (saved || share?.role !== 'guest' || !share.message || share.status === 'live') return null
  return (
    <div className="collab-banner" role="status">
      <span>{share.message}</span>
      <Button onClick={() => void useWorkspace.getState().save(activeId, { saveAs: true })}>Save a Copy…</Button>
    </div>
  )
}

/**
 * Above a document this person shared, whose file something else changed while sharing was paused: it
 * opened as the file is now, and this opens what the others have, in a tab of its own.
 */
function SharedVersion() {
  const activeId = useWorkspace((s) => s.activeId)
  const session = usePausedOffers((s) => s[activeId])
  const [opening, setOpening] = useState(false)
  if (!session) return null
  return (
    <div className="collab-banner" role="status">
      <span>This file was changed outside Writan while sharing was paused, so it isn’t shared now. The shared version is still here, with everyone’s changes.</span>
      <Button
        disabled={opening}
        onClick={() => {
          setOpening(true)
          void collabHooks.goOnApart(session).finally(() => setOpening(false))
        }}
      >
        Open Shared Version
      </Button>
    </div>
  )
}

const EditorViews = memo(function EditorViews() {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const split = useWorkspace((s) => s.split)
  const splitRatio = useWorkspace((s) => s.splitRatio)

  // Keep the session snapshot current.
  useEffect(() => {
    if (!sessionFrozen) persistSession()
  }, [tabs, activeId, split])

  return (
    <div className="views" data-split={split ? '' : undefined} style={split ? ({ '--split': `${splitRatio * 100}%` } as React.CSSProperties) : undefined}>
      <div className="view" data-active={activeId === HOME_TAB_ID} inert={activeId !== HOME_TAB_ID}>
        <Home />
      </div>
      {stripEntries(tabs, activeId).map((entry) =>
        entry.group ? (
          <ImageSet key={entry.group} group={entry.group} members={entry.members} activeId={activeId} />
        ) : (
          <EditorSlot key={entry.id} tab={entry.members[0]} active={entry.id === activeId} pane={split?.[0] === entry.id ? 'left' : split?.[1] === entry.id ? 'right' : undefined} />
        ),
      )}
      {split && <SplitDivider />}
    </div>
  )
})

/**
 * ⇧⌘\: pick the Word document or PDF to show beside this one; again to go back to one pane.
 * Markdown and LaTeX switch to their own source-and-preview split instead.
 */
async function toggleSplit() {
  const ws = useWorkspace.getState()
  if (ws.split) return ws.splitWith(null)
  const tab = ws.tabs.find((t) => t.id === ws.activeId)
  if (!tab) return
  if (!SPLIT_KINDS.has(tab.kind)) {
    const editor = getEditor(tab.id)
    if (editor?.viewMode) editor.viewMode('split')
    else await platform.showMessage('Split view shows two Word documents or PDFs side by side.', 'Split view')
    return
  }
  pickSplit(tab.id)
}

/** The palette, listing the Word documents and PDFs that can go beside `leftId`. */
export function pickSplit(leftId: string) {
  const left = useWorkspace.getState().tabs.find((t) => t.id === leftId)
  if (!left) return
  usePalette.getState().pick({ placeholder: `Show beside “${left.title}”: a Word document or PDF`, items: () => splitChoices(leftId) })
}

function splitChoices(leftId: string): PaletteItem[] {
  const ws = useWorkspace.getState()
  const left = ws.tabs.find((t) => t.id === leftId)!
  const fits = (path?: string) => {
    const kind = path ? kindFromPath(path) : null
    return !!kind && SPLIT_KINDS.has(kind)
  }
  const beside = async (rightId: string | null) => {
    if (!rightId || rightId === leftId) return
    const now = useWorkspace.getState()
    if (!SPLIT_KINDS.has(now.tabs.find((t) => t.id === rightId)?.kind as DocKind)) return
    now.activate(leftId)
    await now.splitWith(rightId)
  }
  const besidePath = async (path: string) => {
    await useWorkspace.getState().openPaths([path])
    await beside(tabOpenedFrom(path)?.id ?? null)
  }
  const open = new Set(ws.tabs.map((t) => t.path))
  const items: PaletteItem[] = ws.tabs
    .filter((t) => t.id !== leftId && SPLIT_KINDS.has(t.kind))
    .map((t) => ({
      id: `tab:${t.id}`,
      label: t.title,
      detail: t.path && !t.path.startsWith('browser:') ? platform.tildify(platform.dirname(t.path)) : undefined,
      group: 'Tabs',
      icon: <KindIcon kind={t.kind} />,
      run: () => beside(t.id),
    }))
  items.push({
    id: 'copy',
    label: `${left.title} (a second copy)`,
    detail: 'Each side scrolls on its own',
    group: 'Tabs',
    icon: <KindIcon kind={left.kind} />,
    run: () => useWorkspace.getState().splitWith(leftId),
  })
  for (const item of [...recentItems(), ...sourceItems()]) {
    if (fits(item.path) && !open.has(item.path!)) items.push({ ...item, run: () => besidePath(item.path!) })
  }
  items.push({
    id: 'choose',
    label: 'Choose a file…',
    group: 'Open',
    run: async () => {
      await useWorkspace.getState().openDialog()
      await beside(useWorkspace.getState().activeId)
    },
  })
  return items
}

export async function runCommand(id: string) {
  const ws = useWorkspace.getState()
  const editor = getEditor(ws.activeId)
  const activeKind = () => ws.tabs.find((t) => t.id === ws.activeId)?.kind
  switch (id) {
    case 'new-tab':
      ws.activate(HOME_TAB_ID)
      break
    case 'new':
      useNewFile.getState().setOpen(true)
      break
    case 'open':
      await ws.openDialog()
      break
    case 'open-folder':
      await chooseFolder()
      break
    case 'open-from-computer':
      openFrom()
      break
    case 'toggle-explorer':
      if (useFolder.getState().root) useFolder.getState().toggleVisible()
      else await runCommand('open-folder')
      break
    case 'close-folder':
      useFolder.getState().close()
      break
    case 'save':
      await ws.save()
      break
    case 'save-as':
      await ws.save(undefined, { saveAs: true })
      break
    case 'convert-file':
      useConvertDialog.getState().openConvert(ws.activeId === HOME_TAB_ID ? null : ws.activeId)
      break
    case 'edit-as-word':
      if (commandAvailable(id)) {
        const { usePdfToWord } = await import('./state/pdfToWord')
        await usePdfToWord.getState().start(ws.activeId)
      }
      break
    case 'ocr-document':
      if (commandAvailable(id)) editor?.actions?.[id]?.()
      break
    case 'copy-markdown': {
      try {
        const { copyTabAsMarkdown } = await import('./lib/convert')
        const md = await copyTabAsMarkdown()
        if (md === null) await platform.showMessage('Open a Word, PowerPoint, Excel, CSV, PDF, or text document to copy as Markdown.', 'Copy as Markdown')
      } catch (err) {
        await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t copy Markdown')
      }
      break
    }
    case 'export-pdf': {
      // Pictures opened together export as one PDF, a page each.
      const group = ws.tabs.find((t) => t.id === ws.activeId)?.group
      if (group) {
        const { exportImageSet } = await import('./lib/imageSet')
        await exportImageSet(group)
        break
      }
      const { exportPdf } = await import('./lib/convert')
      await exportPdf()
      break
    }
    case 'bundle-pdf':
      useConvertDialog.getState().openBundle()
      break
    case 'revert':
      await ws.revert()
      break
    case 'print':
      if (editor?.print) track('feature_used', { feature: 'print', kind: kindOf(activeKind()) })
      await editor?.print?.()
      break
    case 'version-history':
      showVersionHistory()
      break
    case 'password':
      // The Mac's own menu offers it for every tab.
      if (commandAvailable(id)) usePasswordDialog.setState({ tabId: ws.activeId })
      break
    case 'report-render':
      if (ws.activeId !== HOME_TAB_ID) useRenderReport.getState().open(ws.activeId)
      break
    case 'share':
      showSharePanel()
      break
    case 'join-shared':
      showJoinDialog()
      break
    case 'reveal': {
      const tab = ws.tabs.find((t) => t.id === ws.activeId)
      if (tab?.path) await platform.revealInFinder(tab.path)
      break
    }
    case 'close-tab': {
      // A group of pictures is one tab: closing it closes them all.
      const group = ws.tabs.find((t) => t.id === ws.activeId)?.group
      await (group ? ws.closeGroup(group) : ws.closeTab())
      break
    }
    case 'duplicate-tab':
      await ws.duplicateTab()
      break
    case 'reopen-tab':
      await ws.reopenClosed()
      break
    case 'find':
      if (editor?.find) track('feature_used', { feature: 'find', kind: kindOf(activeKind()) })
      editor?.find?.()
      break
    case 'replace':
      if (editor?.replace) track('feature_used', { feature: 'find_replace', kind: kindOf(activeKind()) })
      editor?.replace?.()
      break
    case 'split-view':
      await toggleSplit()
      break
    case 'toggle-left':
      ws.toggleLeft()
      break
    case 'toggle-right':
      ws.toggleRight()
      break
    case 'zoom-in':
      editor?.zoom?.('in')
      break
    case 'zoom-out':
      editor?.zoom?.('out')
      break
    case 'zoom-reset':
      editor?.zoom?.('reset')
      break
    case 'view-read':
      editor?.viewMode?.('read')
      break
    case 'view-split':
      editor?.viewMode?.('split')
      break
    case 'view-write':
      editor?.viewMode?.('write')
      break
    case 'view-cycle':
      editor?.viewMode?.('cycle')
      break
    case 'focus-mode':
      useFocus.getState().toggle()
      break
    case 'typewriter':
      useFocus.getState().toggleTypewriter()
      break
    case 'focus-dim':
      useFocus.getState().toggleDim()
      break
    case 'toggle-fullscreen':
      await platform.toggleFullscreen()
      break
    case 'settings':
      useSettings.getState().setOpen(true)
      break
    case 'command-palette':
      usePalette.getState().setOpen(!usePalette.getState().open)
      break
    case 'ask-agent':
      toggleAsk()
      break
    case 'install-cli':
      try {
        if (await platform.setCliInstalled(true)) {
          await platform.showMessage(`Type ${platform.COMMAND} . in Terminal to open the folder you’re in, or ${platform.COMMAND} and a file’s name to open it. ${platform.COMMAND} status shows what’s running, and ${platform.COMMAND} --help lists the rest.`, `The ${platform.COMMAND} command is installed`)
        }
      } catch (err) {
        await platform.showError(String(err), 'Couldn’t install the command')
      }
      break
    case 'toggle-theme':
      ws.setTheme(ws.theme === 'dark' ? 'light' : 'dark')
      break
    case 'change-theme':
      void import('./components/CommandPalette').then((m) => m.openThemePicker())
      break
    case 'next-tab': {
      const prev = ws.activeId
      ws.activateOffset(1)
      if (useWorkspace.getState().activeId !== prev) blurNonModalOverlay()
      break
    }
    case 'prev-tab': {
      const prev = ws.activeId
      ws.activateOffset(-1)
      if (useWorkspace.getState().activeId !== prev) blurNonModalOverlay()
      break
    }
    case 'quit':
    case 'remove-dev-copy':
      // The Dock's Quit can arrive while Quit is already asking.
      if (quitting) break
      quitting = true
      try {
        if (await confirmDiscardAll()) await leave(id === 'quit' ? platform.quitApp : platform.removeDevCopy)
      } finally {
        // Still here: it was called off.
        quitCalledOff()
        quitting = false
      }
      break
    case 'check-updates':
      openUpdatePanel()
      break
    case 'install-update':
      // Checked first, and again just before the app goes for edits made while the update installed.
      if (restarting) break
      restarting = true
      toldOnRestart.clear()
      try {
        const kept = await keepForRestart()
        // Installing can take a while, and the others go on until it asks again.
        restartCalledOff()
        if (kept) await installUpdate({ restart: true, keep: keepForRestart })
      } finally {
        restartCalledOff()
        restarting = false
      }
      break
  }
}

/** Before the app goes: gets what's still being typed, and what the others in shared documents
 * haven't sent yet, so it's saved with the rest. Returns how to call it off. */
async function collectShared(): Promise<() => void> {
  await Promise.all(useWorkspace.getState().tabs.map((t) => getEditor(t.id)?.commitPending?.()))
  const all = await Promise.all(useWorkspace.getState().tabs.map((t) => collabHooks.collect(t.id)))
  return () => all.forEach((goOnSharing) => goOnSharing())
}
/** What quitting, and installing an update, collected last. */
let quitCalledOff = () => {}
let restartCalledOff = () => {}

/**
 * Install and restart: the new version opens where this one was, the way it does after a crash.
 * Unsaved tabs, untitled ones too, go into crash recovery instead of being saved or discarded, and
 * the session keeps the tabs, the one in front and split view. When recovery can't keep a tab, or
 * a shared document's changes haven't reached the person sharing it, it says so and returns false.
 */
async function keepForRestart(): Promise<boolean> {
  const ws = useWorkspace.getState
  restartCalledOff()
  const goOnSharing = await collectShared()
  restartCalledOff = goOnSharing
  // A picture opened out of a document goes back into it, which recovery then keeps with the document.
  for (const tab of ws().tabs.filter((t) => t.embeddedIn && t.dirty)) {
    await ws()
      .save(tab.id, { quiet: true })
      .catch(() => false)
  }
  await flushAutosave()
  // Someone else's shared document is theirs to save, once what was done here reaches them.
  const copies = await guestCopies('Restart', toldOnRestart)
  if (!copies) return false
  const recovery = await import('./lib/recoveryQuit')
  const missing = new Set(await recovery.keepUnsaved())
  const lost = ws().tabs.find((t) => missing.has(t.id) && collabHooks.keeper(t.id) === null)
  const sent: string[] = []
  for (const tab of guestTabs().filter((t) => !copies.includes(t.id))) {
    if (await collabHooks.settled(tab.id)) {
      // One that's kept here opens again as it was, shared.
      if (!collabHooks.session(tab.id)?.all) sent.push(tab.id)
      continue
    }
    if (!ws().tabs.some((t) => t.id === tab.id)) continue
    ws().activate(tab.id)
    const host = collabHooks.keeper(tab.id) ?? 'the person sharing it'
    // They may be asleep for hours, which mustn't hold up the update.
    const anyway = await platform.confirmDialog(`Some of your changes to “${tab.title}” haven’t reached ${host} yet, and restarting now would lose them. To keep them, cancel and save a copy first, or try again once ${host} can be reached.`, { okLabel: 'Restart Anyway', danger: true })
    if (!anyway) return false
  }
  if (lost) {
    ws().activate(lost.id)
    await platform.showMessage('Writan couldn’t keep its unsaved changes for the restart. Save it, then install the update.', `“${lost.title}”`)
    return false
  }
  // Those have everything, so a copy would be of no use.
  const keepAgain = await recovery.leaveOut(sent)
  restartCalledOff = () => {
    goOnSharing()
    keepAgain()
  }
  persistSession()
  return true
}

/** The tabs following someone else's shared document. */
const guestTabs = () => useWorkspace.getState().tabs.filter((t) => collabHooks.keeper(t.id) !== null)

/**
 * Those of the `tabs` that have something the person sharing hasn't got, kept in crash recovery for
 * the next launch. There it's shared again if it's kept on this computer (`collabHooks.session`), and
 * otherwise a copy of the person's own: nothing merges that. Without a connection, those in `told` aren't waited for again.
 */
async function keepGuestCopies(tabs: DocTab[], told: Set<string>): Promise<string[]> {
  const settled = await Promise.all(tabs.map((t) => collabHooks.settled(t.id, told.has(t.id) && collabHooks.offline(t.id) ? 0 : undefined)))
  const unsent = tabs.filter((g, i) => !settled[i] && useWorkspace.getState().tabs.some((t) => t.id === g.id && t.dirty))
  if (!unsent.length) return []
  await Promise.all(unsent.map((t) => collabHooks.keepUnsent(t.id)))
  const missing = new Set(await (await import('./lib/recoveryQuit')).keepUnsaved())
  return unsent.map((t) => t.id).filter((id) => !missing.has(id))
}

/**
 * `keepGuestCopies`, saying so once for each tab (`told`). While the person reads that, the connection
 * can come back and their changes go, or someone else's document can become theirs to keep, so what
 * comes out is how it is after their answer. Null if they'd rather stay.
 */
async function guestCopies(how: 'Quit' | 'Restart', told: Set<string>): Promise<string[] | null> {
  let tabs = guestTabs()
  for (;;) {
    const copies = await keepGuestCopies(tabs, told)
    if (copies.every((id) => told.has(id))) return copies
    if (!(await confirmCopiesKept(copies, how))) return null
    copies.forEach((id) => told.add(id))
    // One whose sharing has ended meanwhile isn't a guest's any more, but was promised.
    const now = new Set([...guestTabs().map((t) => t.id), ...copies])
    tabs = useWorkspace.getState().tabs.filter((t) => now.has(t.id))
  }
}
/** What Install and restart has said already: it goes through this twice. */
const toldOnRestart = new Set<string>()

/** Says what becomes of those copies. Returns false if the person would rather stay. */
async function confirmCopiesKept(kept: string[], how: 'Quit' | 'Restart'): Promise<boolean> {
  const tabs = useWorkspace.getState().tabs.filter((t) => kept.includes(t.id))
  if (!tabs.length) return true
  useWorkspace.getState().activate(tabs[0].id)
  const hosts = [...new Set(tabs.map((t) => collabHooks.keeper(t.id) ?? 'The person sharing'))]
  const [one] = tabs.length === 1 ? tabs : []
  const what = one ? `your copy of “${one.title}”, with everything you typed` : `your copies of ${tabs.length} shared documents, with everything you typed`
  const it = one ? 'it’s a document' : 'they’re documents'
  const whose = hosts.length === 1 ? hosts[0] : 'the others'
  // They go on being shared, and only arrive later.
  if (tabs.every((t) => collabHooks.session(t.id)?.all)) {
    return platform.confirmDialog(`Writan keeps them, and opens ${one ? `“${one.title}”` : `the ${tabs.length} shared documents`} again next time. They go once ${whose === 'The person sharing' ? 'the person sharing' : whose} ${hosts.length === 1 ? 'has it' : 'have them'} open too.`, {
      title: `${how} before ${whose === 'The person sharing' ? 'the person sharing' : whose} ${hosts.length === 1 ? 'has' : 'have'} your last changes?`,
      okLabel: how,
    })
  }
  return platform.confirmDialog(`Writan keeps ${what}, and opens ${one ? 'it' : 'them'} again next time. Then ${it} of your own: not shared, and what you typed isn’t added to ${hosts.length === 1 && hosts[0] !== 'The person sharing' ? `${hosts[0]}’s` : 'the shared one'}.`, {
    title: `${how} before ${hosts.length === 1 ? `${hosts[0] === 'The person sharing' ? 'the person sharing' : hosts[0]} has` : 'the others have'} your last changes?`,
    okLabel: how,
  })
}

/** Install and restart is checking or installing: a second click waits for it. */
let restarting = false

/** Goes, once confirmDiscardAll has its answers. When that fails Writan is still here, with
 * everything unsaved, so that's looked after again. Not after `go` worked: the page lives on for a
 * moment, and what the person discarded mustn't be kept after all. */
async function leave(go: () => Promise<void>): Promise<void> {
  try {
    // As late as it can be, so a crash until then still brings everything back.
    // The installer on Windows ends Writan.
    await installUpdate({ restart: false, keep: () => closeOnQuit().then(() => true) })
    await flushAnalytics({ final: true })
    await closeOnQuit()
    const handedOver = collabHooks.handOver()
    if (handedOver) {
      // Nobody has to watch that.
      goingAway = true
      const hidden = await platform.hideWindow()
      await handedOver
      // Someone opened Writan again meanwhile: it starts over, as it would have a moment later.
      if (go !== platform.removeDevCopy && (wanted || (hidden && (await platform.windowShows())))) return location.reload()
    }
    await go()
  } catch (err) {
    if (goingAway) await platform.showWindow()
    goingAway = false
    if (wanted) drainOpens()
    wanted = false
    stayed()
    // A password question they closed.
    if (err === 'cancelled') return
    await platform.showError(String((err as Error)?.message ?? err), 'Writan couldn’t quit')
  }
}
let stayed = () => {}
/** Quitting, with only the documents on their way to someone else left to wait for, and whether someone opened a
 * file meanwhile. */
let goingAway = false
let wanted = false
let drainOpens = () => {}

/** Walk through unsaved tabs (like macOS “Review Changes”). Returns false if the user cancels. */
async function confirmDiscardAll(): Promise<boolean> {
  persistSession()
  sessionFrozen = true
  const resume: (() => void)[] = []
  let leaving = false
  let goOnSharing = () => {}
  try {
    goOnSharing = await collectShared()
    const review = async (tabs: DocTab[]) => {
      for (const tab of tabs) {
        // Someone else's shared document: theirs to save, once they have what was done here, even
        // when nothing looks unsaved (an undo back to the start can still be on its way).
        const guest = collabHooks.keeper(tab.id) !== null
        if (guest && (await collabHooks.settled(tab.id))) continue
        if (!guest && !useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.dirty) continue
        useWorkspace.getState().activate(tab.id)
        // Until every question is answered: a tab whose changes were discarded mustn't save them after all.
        resume.push(holdAutosave(tab.id))
        if (!(await savedOrDiscarded(tab.id))) return false
      }
      return true
    }
    // Pictures out of documents first: saving one changes its document, which comes after.
    if (!(await review(useWorkspace.getState().tabs.filter((t) => t.embeddedIn)))) {
      sessionFrozen = false
      return false
    }
    // Autosaved tabs just save; only the rest need asking about.
    await flushAutosave()
    // Only a file on a server can be out of reach.
    const servers = useWorkspace.getState().tabs.some((t) => t.dirty && isServerPath(t.path)) ? await import('./state/serverTabs') : null
    const onServers = (await servers?.keepForServers()) ?? []
    const unsent = await keepGuestCopies(guestTabs(), new Set())
    let kept = [...onServers, ...unsent]
    if (!(await review(useWorkspace.getState().tabs.filter((t) => !t.embeddedIn && !kept.includes(t.id)))) || (servers && !(await servers.confirmKept(onServers)))) {
      sessionFrozen = false
      return false
    }
    // How it is now, after every question. A copy that can't be kept after all is asked about.
    const copies = await guestCopies('Quit', new Set())
    if (!copies || !(await review(useWorkspace.getState().tabs.filter((t) => unsent.includes(t.id) && !copies.includes(t.id))))) {
      sessionFrozen = false
      return false
    }
    kept = [...onServers, ...copies]
    // Every other unsaved tab was saved or discarded on purpose: nothing to bring back next launch.
    await import('./lib/recoveryQuit')
      .then((m) => m.discardRecovery(kept))
      .catch((err) => console.error('Failed to discard crash recovery:', err))
    leaving = true
    quitCalledOff = goOnSharing
    stayed = () => {
      sessionFrozen = false
      reopenAfterQuit()
      for (const go of resume) go()
      void import('./lib/recoveryQuit').then((m) => m.resumeRecovery())
    }
    return true
  } catch (err) {
    sessionFrozen = false
    throw err
  } finally {
    if (!leaving) {
      for (const go of resume) go()
      goOnSharing()
    }
  }
}

let sessionFrozen = false
/** Quit is asking about unsaved tabs. */
let quitting = false

/** Whether a command does anything right now, for the command palette. */
export function commandAvailable(command: string) {
  const ws = useWorkspace.getState()
  const tab = ws.tabs.find((t) => t.id === ws.activeId)
  if (!editorHandles(command)) return false
  switch (command) {
    case 'save':
    case 'save-as':
    case 'close-tab':
    case 'duplicate-tab':
      return !!tab
    case 'convert-file':
      return !!tab && targetsForKind(tab.kind).length > 0
    case 'edit-as-word':
      return tab?.kind === 'pdf'
    case 'ocr-document':
      return tab?.kind === 'pdf' || tab?.kind === 'image'
    case 'copy-markdown':
      return !!tab && canExportMarkdown(tab.kind)
    case 'export-pdf':
      return !!tab && targetsForKind(tab.kind).some((t) => t.format === 'pdf')
    case 'bundle-pdf':
      return ws.tabs.some((t) => canIncludeInPdfBundle(t.kind))
    case 'revert':
      return !!tab?.path && !tab.path.startsWith('browser:')
    case 'reveal':
      return !!tab?.path && !tab.path.startsWith('browser:') && !isRemotePath(tab.path)
    case 'reopen-tab':
      return ws.closedPaths.length > 0
    case 'toggle-left':
    case 'toggle-right':
      return !!tab
    case 'install-update':
      return false
    case 'version-history':
      // A paired computer keeps its own files; a server keeps their versions too.
      return !!tab && (!isRemotePath(tab.path) || isServerPath(tab.path))
    case 'password':
      return !!tab && canSetPassword(tab)
    case 'report-render':
      return !!tab
    case 'share':
      return !!tab && canShare(tab.id)
    case 'split-view':
      return !!ws.split || (!!tab && SPLIT_KINDS.has(tab.kind))
    case 'close-folder':
      return !!useFolder.getState().root
    case 'open-from-computer':
      return platform.isTauri
    case 'install-cli':
      return platform.isTauri && platform.isMac
    case 'ask-agent':
      return canAsk()
  }
  return true
}

/** Commands that only mean something in some editors; elsewhere the key goes to the document (Ctrl+E centers text in Word). */
export function editorHandles(command: string) {
  const editor = getEditor(useWorkspace.getState().activeId)
  if (command.startsWith('view-')) return !!editor?.viewMode
  if (command.startsWith('zoom-')) return !!editor?.zoom
  // An editor without its own find or print keeps the keys for itself.
  if (command === 'find') return !!editor?.find
  if (command === 'replace') return !!editor?.replace
  if (command === 'print') return !!editor?.print
  if (command === 'ocr-document') return !!editor?.actions?.[command]
  // Elsewhere ⌘J is the editor's (or the browser's).
  if (command === 'ask-agent') return canAsk()
  return true
}

export default function App() {
  const dropHover = useWorkspace((s) => s.dropHover)
  const settingsOpen = useSettings((s) => s.open)
  const serversOn = useServersOn((s) => s.on)
  const openingFrom = useServersOn((s) => s.from)
  const setupOpen = useSetup((s) => s.open)
  const newFileOpen = useNewFile((s) => s.open)
  const convertOpen = useConvertDialog((s) => s.open)
  const paletteOpen = usePalette((s) => s.open)
  const historyOpen = useVersionHistory((s) => !!s.tabId)
  const themeEditorOpen = useThemeEditor((s) => !!s.session)
  const shareJoining = useSharePanel((s) => s.joining)
  const renderReportOpen = useRenderReport((s) => !!s.tabId)
  const passwordOpen = usePasswordDialog((s) => !!s.tabId)
  const texOffer = useTex((s) => s.offer)
  const texRemoval = useTex((s) => !!s.removal)
  const focus = useFocus((s) => s.on)
  const dim = useFocus(dimming)
  const typewriter = useFocus((s) => s.typewriter)
  const explorer = useFolder((s) => !!s.root && s.visible)
  const started = useRef(false)
  /** The last session is open again: opens from Finder or the command line can go ahead. */
  const restored = useRef(false)

  // Startup: restore the last session if Writan didn't quit, then open anything Finder handed us.
  useEffect(() => {
    const unlisteners: Promise<() => void>[] = []
    const drainPending = async () => {
      const opens = await platform.takePendingOpens()
      if (!opens.length) return
      // Opened from Finder or the command line: show it, not whatever was covering the window.
      useSettings.getState().setOpen(false)
      usePalette.getState().setOpen(false)
      useNewFile.getState().setOpen(false)
      useVersionHistory.getState().show(null)
      const plain = opens.filter((o) => !o.as).map((o) => o.path)
      if (plain.length) await useWorkspace.getState().openPaths(plain)
      const asWord = opens.filter((o) => o.as === 'docx').map((o) => o.path)
      if (asWord.length) {
        const { usePdfToWord } = await import('./state/pdfToWord')
        void usePdfToWord.getState().openFiles(asWord)
      }
    }
    // Windows starts Writan once for each file picked in File Explorer, so pictures opened together
    // arrive one by one, the first even before Writan has started: wait for the rest, so they open
    // as one group.
    let drainTimer: ReturnType<typeof setTimeout> | undefined
    // Resolves when the next debounced drain has opened its files (startup waits on it).
    let drained: (() => void) | null = null
    const openRequested = () => {
      // Startup opens what's waiting once the session is back.
      if (!restored.current) return
      if (goingAway) return void (wanted = true)
      if (!platform.isWindows) return void drainPending()
      clearTimeout(drainTimer)
      drainTimer = setTimeout(
        () =>
          void drainPending().finally(() => {
            drained?.()
            drained = null
          }),
        300,
      )
    }
    drainOpens = openRequested
    let disposed = false
    let stopRecovery: (() => void) | undefined
    const recoveryReady = loadRecovery()
      .then((m) => {
        if (!disposed) stopRecovery = m.startRecovery()
      })
      .catch((err) => {
        console.error('Failed to start crash recovery:', err)
      })
    if (!started.current) {
      started.current = true
      void (async () => {
        // Crash recovery first: restoreSession reads it.
        await recoveryReady
        await restoreSession()
        appLaunched()
        restored.current = true
        // On Windows, files picked together arrive one by one: the same debounce as later
        // arrivals groups them, and the warm-up below starts after they open, not alongside them.
        if (platform.isWindows) {
          await new Promise<void>((resolve) => {
            drained = resolve
            openRequested()
          })
        } else await drainPending()
        if (platform.isTauri) void import('./collab/checkPaused').then((m) => m.checkPaused())
      })().finally(preloadOfficeEditors)
    }
    unlisteners.push(platform.listen<string>('menu', (id) => void runCommand(id)))
    unlisteners.push(platform.listen('open-requested', openRequested))
    unlisteners.push(
      platform.onFileDrop(
        (paths) => void useWorkspace.getState().openPaths(paths),
        (on) => useWorkspace.getState().setDropHover(on),
      ),
    )
    unlisteners.push(
      platform.onCloseRequested(async (close) => {
        try {
          if (await confirmDiscardAll()) await leave(close)
        } finally {
          quitCalledOff()
        }
      }),
    )
    // Shortcuts changed in Settings: the menu is built with the defaults.
    void syncMenu()
    const stopUpdateChecks = startUpdateChecks()
    void resetNative()
    // AI agents connect through Writan's MCP server when Settings › AI lets them.
    let stopAgents: (() => void) | undefined
    let loadingAgents = false
    let stopAiWatch: (() => void) | undefined
    const loadAgents = () => {
      if (stopAgents || loadingAgents || disposed) return
      loadingAgents = true
      void import('./collab/agents/bridge')
        .then((m) => {
          loadingAgents = false
          if (disposed) return
          stopAgents = m.followAiSettings(useAi)
          stopAiWatch?.()
          stopAiWatch = undefined
        })
        .catch((err) => {
          loadingAgents = false
          if (disposed || !useAi.getState().agents) return
          useAgentsStatus.setState({ state: 'error', local: null, message: err instanceof Error ? err.message : String(err) })
        })
    }
    stopAiWatch = useAi.subscribe((s) => {
      if (s.agents) loadAgents()
      else if (!stopAgents && useAgentsStatus.getState().state === 'error') {
        useAgentsStatus.setState({ state: 'off', local: null, message: null })
      }
    })
    if (useAi.getState().agents) loadAgents()
    // Off since last time: make sure the background MCP server stopped, in case stopping it failed.
    else if (platform.isTauri) void inOrder((invoke) => invoke('agents_disable')).catch(() => {})
    const stopAnalytics = startAnalytics()
    const stopAutosave = startAutosave()
    const stopFolderPalette = startFolderPalette()
    // The person's other computers, and their agents' way into documents opened from them.
    const stopRemote = startRemote()
    const stopServers = watchForServers()
    // Recent files and folders expire after the days Settings › General allows.
    pruneRecents()
    const pruneTimer = window.setInterval(pruneRecents, 3_600_000)
    const stopLastOffice = trackLastOffice()
    const stopPruneOnChange = useSettings.subscribe((s, prev) => s.recentDays !== prev.recentDays && pruneRecents())
    return () => {
      disposed = true
      clearTimeout(drainTimer)
      // A startup waiting on that drain goes on rather than waiting for ever.
      drained?.()
      window.clearInterval(pruneTimer)
      stopLastOffice()
      stopPruneOnChange()
      stopUpdateChecks()
      stopAiWatch?.()
      stopAgents?.()
      stopAnalytics()
      stopAutosave()
      stopRecovery?.()
      stopFolderPalette()
      stopRemote()
      stopServers()
      unlisteners.forEach((u) => void u.then((fn) => fn()))
    }
  }, [])

  // Keyboard shortcuts (state/keyboard.ts), while no dialog that has the keyboard to itself is open.
  useEffect(() => {
    // ⌘ (Ctrl) comes down before the ⌘, or ⌘K it starts: fetch Settings and the palette then.
    const preload = (e: KeyboardEvent) => {
      if (e.key !== (platform.isMac ? 'Meta' : 'Control')) return
      void SettingsPanel.preload().catch(() => {})
      void CommandPalette.preload().catch(() => {})
    }
    window.addEventListener('keydown', preload, true)
    const stop = listenForShortcuts({
      tabId: () => useWorkspace.getState().activeId,
      paused: () => useSettings.getState().open || useSetup.getState().open || useNewFile.getState().open || !!useVersionHistory.getState().tabId || useSharePanel.getState().joining || !!usePasswordDialog.getState().tabId || !!useName.getState().asking,
      paletteOpen: () => usePalette.getState().open,
      goToTab: (index) => {
        const ws = useWorkspace.getState()
        const prev = ws.activeId
        ws.activateIndex(index)
        if (useWorkspace.getState().activeId !== prev) blurNonModalOverlay()
      },
      runApp: (id) => {
        if (!editorHandles(id)) return false
        void runCommand(id)
        return true
      },
      menuOwnsApp: platform.isTauri && platform.isMac,
    })
    return () => {
      window.removeEventListener('keydown', preload, true)
      stop()
    }
  }, [])

  // Browser-only drag & drop (inside the app, Tauri delivers dropped paths natively).
  useEffect(() => {
    if (platform.isTauri) return
    const over = (e: DragEvent) => {
      if (e.dataTransfer?.types.includes('Files')) {
        e.preventDefault()
        useWorkspace.getState().setDropHover(true)
      }
    }
    const leave = (e: DragEvent) => {
      if (!e.relatedTarget) useWorkspace.getState().setDropHover(false)
    }
    const drop = async (e: DragEvent) => {
      if (!e.dataTransfer?.files.length) return
      e.preventDefault()
      useWorkspace.getState().setDropHover(false)
      const files = await Promise.all(Array.from(e.dataTransfer.files).map(platform.fileToOpened))
      useWorkspace.getState().openFiles(files)
    }
    window.addEventListener('dragover', over)
    window.addEventListener('dragleave', leave)
    window.addEventListener('drop', drop)
    return () => {
      window.removeEventListener('dragover', over)
      window.removeEventListener('dragleave', leave)
      window.removeEventListener('drop', drop)
    }
  }, [])

  return (
    <div className="app" data-focus={focus || undefined} data-focus-dim={dim || undefined} data-typewriter={typewriter || undefined}>
      <TitleBar />
      {/* One rounded panel under the tabs: the tab in front joins it. */}
      <div className="app-body">
        <SharingEnded />
        <SharedVersion />
        <div className="app-main">
          {explorer && (
            <Suspense fallback={null}>
              <Explorer />
            </Suspense>
          )}
          <EditorViews />
        </div>
      </div>
      {settingsOpen && (
        <Suspense fallback={null}>
          <SettingsPanel />
        </Suspense>
      )}
      {newFileOpen && (
        <Suspense fallback={null}>
          <NewFilePicker />
        </Suspense>
      )}
      {convertOpen && (
        <Suspense fallback={null}>
          <ConvertModal />
        </Suspense>
      )}
      {paletteOpen && (
        <Suspense fallback={null}>
          <CommandPalette />
        </Suspense>
      )}
      {themeEditorOpen && (
        <Suspense fallback={null}>
          <ThemeEditorHost />
        </Suspense>
      )}
      {historyOpen && (
        <Suspense fallback={null}>
          <VersionHistory />
        </Suspense>
      )}
      {setupOpen && (
        <Suspense fallback={null}>
          <SetupScreen />
        </Suspense>
      )}
      {texOffer && (
        <Suspense fallback={null}>
          <TexInstall />
        </Suspense>
      )}
      {texRemoval && (
        <Suspense fallback={null}>
          <TexRemove />
        </Suspense>
      )}
      {(focus || dim || typewriter) && (
        <LazyBoundary>
          <FocusMode />
        </LazyBoundary>
      )}
      {shareJoining && (
        <LazyBoundary onError={() => useSharePanel.setState({ joining: false })}>
          <JoinDialog />
        </LazyBoundary>
      )}
      {renderReportOpen && (
        <Suspense fallback={null}>
          <RenderReportDialog />
        </Suspense>
      )}
      {passwordOpen && (
        <Suspense fallback={null}>
          <PasswordDialog />
        </Suspense>
      )}
      <ArrivalsHost />
      <CollectingHost />
      <AskHost />
      <FloatingMenuHost />
      <NameDialog />
      {/* Before Servers, whose questions go over it. */}
      {openingFrom && (
        <Suspense fallback={null}>
          <OpenFrom id={openingFrom} />
        </Suspense>
      )}
      {serversOn && (
        <Suspense fallback={null}>
          <Servers />
        </Suspense>
      )}
      <Dialogs />
      {dropHover && (
        <div className="drop-overlay">
          <div className="pill">Drop to open</div>
        </div>
      )}
      <LinuxResizeHandles />
    </div>
  )
}
