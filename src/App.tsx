import { Component, lazy, memo, Suspense, useEffect, useMemo, useRef, useState } from 'react'
import type { ComponentType, ErrorInfo, ReactNode } from 'react'
import type { PaletteItem } from './state/modals'
import {
  showJoinDialog,
  showSharePanel,
  showVersionHistory,
  sourceItems,
  useConvertDialog,
  useNewFile,
  usePalette,
  useSharePanel,
  useThemeEditor,
  useVersionHistory,
} from './state/modals'
import { KindIcon } from './components/ui'
import { FocusMode } from './components/FocusMode'
import { Home } from './components/Home'
import { recentItems } from './components/paletteItems'
import { canShare } from './components/ShareButton'
import { startFolderPalette } from './lib/folderFiles'
import { canExportMarkdown, canIncludeInPdfBundle, targetsForKind, usesOcr } from './lib/convertMeta'
import { Dialogs } from './components/Dialogs'
import { TitleBar } from './components/TitleBar'
import { CenterState } from './components/ui'
import type { DocKind } from './lib/kinds'
import { kindFromPath } from './lib/kinds'
import * as platform from './lib/platform'
import { flushAutosave, startAutosave } from './lib/autosave'
import { resetNative } from './collab/transport'
import { Arrivals } from './collab/Arrivals'
import { useAi } from './state/ai'
import { discardRecovery, resumeRecovery, startRecovery } from './lib/recovery'
import { installUpdate, openUpdatePanel, startUpdateChecks } from './lib/updater'
import { startPlugins } from './state/plugins'
import { flushAnalytics, track } from './state/analytics'
import { documentFailed, editorShown } from './lib/analytics/documents'
import { kindOf } from './lib/analytics/events'
import { appLaunched, startAnalytics, trackError } from './lib/analytics/usage'
import { dimming, useFocus } from './state/focus'
import { chooseFolder, useFolder } from './state/folder'
import { useSettings } from './state/settings'
import { useSetup } from './state/setup'
import { useTex } from './state/tex'
import type { Scope } from './state/shortcuts'
import { engineKeysOf, keysFor, keysFromEvent, movedBuiltIn, shortcutFor, syncMenu } from './state/shortcuts'
import type { DocTab } from './state/workspace'
import { collabHooks, ensureTabLoaded, getEditor, HOME_TAB_ID, persistSession, pruneRecents, restoreSession, SPLIT_KINDS, stripEntries, useWoken, useWorkspace } from './state/workspace'

const CommandPalette = lazy(() => import('./components/CommandPalette').then((m) => ({ default: m.CommandPalette })))
const Explorer = lazy(() => import('./components/Explorer').then((m) => ({ default: m.Explorer })))
const ThemeEditorHost = lazy(() => import('./components/ThemeEditor').then((m) => ({ default: m.ThemeEditorHost })))
const VersionHistory = lazy(() => import('./components/VersionHistory').then((m) => ({ default: m.VersionHistory })))
const NewFilePicker = lazy(() => import('./components/NewFile').then((m) => ({ default: m.NewFilePicker })))
const ConvertModal = lazy(() => import('./components/ConvertDialog').then((m) => ({ default: m.ConvertModal })))
const TexInstall = lazy(() => import('./components/TexInstall').then((m) => ({ default: m.TexInstall })))
const TexRemove = lazy(() => import('./components/TexInstall').then((m) => ({ default: m.TexRemove })))
const JoinDialog = lazy(() => import('./components/Share').then((m) => ({ default: m.JoinDialog })))
const ImageSetSidebar = lazy(() => import('./components/ImageSet').then((m) => ({ default: m.ImageSetSidebar })))

export interface EditorProps {
  tab: DocTab
  active: boolean
  /** On screen in split view's other pane: not focused, but not to be put to sleep either. */
  visible?: boolean
}

// Each editor loads only when a tab of that type opens, which keeps launch fast. Word,
// PowerPoint, PDF, Markdown and text live here. Images is built in too, but its viewer is the
// plugin bundle at /plugins/images/, so that kind falls through to PluginEditor, as optional
// plugins do (see plugins/api.ts).
//
// The office editors (Word, PowerPoint, Excel) also load while the app sits idle after launch,
// with the document engine and its fonts, so the first document opens without waiting for them.
// An editor that has loaded renders directly rather than through Suspense: React holds back a
// suspended view for up to 300 ms after showing its fallback, which would be most of the time
// it takes to open a document.
type EditorModule = { default: ComponentType<EditorProps> }
const EDITOR_LOADERS: Record<string, () => Promise<EditorModule>> = {
  md: () => import('./editors/markdown/MarkdownEditor'),
  txt: () => import('./editors/text/TextEditor'),
  pdf: () => import('./editors/pdf/PdfEditor'),
  docx: () => import('./editors/docx/DocxEditor'),
  pptx: () => import('./editors/pptx/PptxEditor'),
  xlsx: () => import('./editors/xlsx/SheetEditor'),
  csv: () => import('./editors/xlsx/SheetEditor'),
}
const loadedEditors: Record<string, ComponentType<EditorProps>> = {}
const OFFICE_KINDS: ReadonlySet<string> = new Set(['docx', 'pptx', 'xlsx', 'csv'])
const loadEditor = (kind: string) => {
  // An Office editor needs the engine and fonts next: fetch them alongside its code.
  if (OFFICE_KINDS.has(kind)) void import('./engine/preload').then((m) => m.startOfficeOpen()).catch(() => {})
  return EDITOR_LOADERS[kind]().then((m) => {
    loadedEditors[kind] = m.default
    return m
  })
}
const BUILT_IN_EDITORS: Record<string, React.LazyExoticComponent<ComponentType<EditorProps>>> = Object.fromEntries(
  Object.keys(EDITOR_LOADERS).map((kind) => [kind, lazy(() => loadEditor(kind))]),
)
const PluginEditor = lazy(() => import('./plugins/PluginEditor'))
const editorFor = (kind: DocKind): ComponentType<EditorProps> => loadedEditors[kind] ?? BUILT_IN_EDITORS[kind] ?? PluginEditor

/**
 * Warms the office editors and engine the session is likely to need, once the app is idle.
 * Recent and open office files are the predictor; a session whose files are all Markdown or text
 * does not compile the 8 MB engine in the background. A new install, with no files, warms it. Called after the startup opens so it doesn't compete with them.
 */
function preloadOfficeEditors() {
  const idle = (f: () => void) => (typeof window.requestIdleCallback === 'function' ? window.requestIdleCallback(f, { timeout: 3000 }) : globalThis.setTimeout(f, 1500))
  const yieldStep = () => new Promise<void>((r) => globalThis.setTimeout(r, 0))
  idle(() => {
    const { tabs, recents } = useWorkspace.getState()
    const likely = new Set<string>()
    for (const tab of tabs) if (OFFICE_KINDS.has(tab.kind)) likely.add(tab.kind === 'csv' ? 'xlsx' : tab.kind)
    // Someone whose session and recent files are all Markdown or plain text should not compile an
    // 8 MB Office engine or decode its fonts in the background. Recent files are the predictor.
    for (const recent of recents.slice(0, 12)) {
      const kind = kindFromPath(recent.path)
      if (kind && OFFICE_KINDS.has(kind)) likely.add(kind === 'csv' ? 'xlsx' : kind)
    }
    // Nothing to go on (a new install): warm them all, since a first file is most often Office.
    if (!tabs.length && !recents.length) for (const kind of ['docx', 'pptx', 'xlsx']) likely.add(kind)
    if (!likely.size) return
    void (async () => {
      await Promise.all(['docx', 'pptx', 'xlsx'].filter((kind) => likely.has(kind)).map((kind) => loadEditor(kind).catch(() => {})))
      await yieldStep()
      // An office document on screen has loaded and compiled the engine. Warming it up again would
      // only hold up that document's first edits.
      const { tabs, activeId } = useWorkspace.getState()
      if (tabs.some((t) => t.id === activeId && OFFICE_KINDS.has(t.kind))) return
      const m = await import('./engine/preload').catch(() => null)
      await m?.preloadEngine().catch(() => {})
    })()
  })
}

const SettingsPanel = lazy(() => import('./components/Settings'))
const SetupScreen = lazy(() => import('./components/Setup'))

class EditorBoundary extends Component<{ name: string; tabId: string; kind: DocKind; children: ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null }
  static getDerivedStateFromError(error: Error) {
    return { error }
  }
  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error(error, info.componentStack)
    documentFailed(this.props.tabId, 'render')
    trackError(error, 'render', kindOf(this.props.kind))
  }
  render() {
    if (!this.state.error) return this.props.children
    return (
      <CenterState title={`Couldn’t open “${this.props.name}”`}>
        <p className="muted">The file may be damaged or use features Writan can’t read yet.</p>
        <code className="faint mono" style={{ fontSize: 12, userSelect: 'text' }}>
          {this.state.error.message}
        </code>
      </CenterState>
    )
  }
}

/**
 * One tab's editor. Memoized so switching tabs only re-renders the two tabs involved.
 * A tab's editor loads the first time the tab is shown: tabs restored from the last session or
 * opened in the background cost nothing (a large document can take hundreds of MB in WebKit)
 * until you look at them. After that it stays loaded, so switching back is instant.
 */
const EditorSlot = memo(function EditorSlot({ tab, active, pane }: EditorProps & { pane?: 'left' | 'right' }) {
  // Keep the same component when an editor finishes preloading, so the first edit cannot remount it.
  const Editor = useMemo(() => editorFor(tab.kind), [tab.kind])
  const visible = !!pane && !active
  // An agent can wake a tab nobody has looked at yet, to work in it.
  const woken = useWoken((s) => !!s[tab.id])
  const [shown, setShown] = useState(active || visible || woken)
  if ((active || visible || woken) && !shown) setShown(true)
  useEffect(() => {
    if (shown && tab.deferred) void ensureTabLoaded(tab.id)
    if (shown && !tab.deferred) editorShown(tab.id)
  }, [shown, tab.deferred, tab.id])
  return (
    <div
      className="view"
      data-active={active || visible}
      data-pane={pane}
      data-focused={pane ? active : undefined}
      inert={!active && !visible}
      // In split view, using the other pane moves the focus (and the commands) to it.
      onPointerDownCapture={visible ? () => useWorkspace.getState().activate(tab.id) : undefined}
      onFocusCapture={visible ? () => useWorkspace.getState().activate(tab.id) : undefined}
    >
      {shown &&
        (tab.deferred ? (
          <CenterState spinner />
        ) : (
          <EditorBoundary key={tab.loadId} name={tab.title} tabId={tab.id} kind={tab.kind}>
            <Suspense fallback={<CenterState spinner />}>
              <Editor key={tab.loadId} tab={tab} active={active} visible={visible} />
            </Suspense>
          </EditorBoundary>
        ))}
    </div>
  )
})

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
      {shown && (
        <Suspense fallback={null}>
          <ImageSetSidebar group={group} members={members} activeId={activeId} />
        </Suspense>
      )}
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

const EditorViews = memo(function EditorViews() {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const split = useWorkspace((s) => s.split)
  const splitRatio = useWorkspace((s) => s.splitRatio)

  // Keep the session snapshot current.
  useEffect(() => {
    if (!sessionFrozen) persistSession()
  }, [tabs, activeId])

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
    await beside(useWorkspace.getState().tabs.find((t) => t.path === path)?.id ?? null)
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
    case 'export-markdown': {
      // A picture's Markdown needs OCR, which runs in the Convert dialog where it can be cancelled.
      const active = ws.tabs.find((t) => t.id === ws.activeId)
      if (active && usesOcr(active.kind, 'md')) useConvertDialog.getState().openConvert(active.id, 'md')
      else {
        const { convertAndDeliver } = await import('./lib/convert')
        await convertAndDeliver(undefined, 'md', 'open')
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
      const { convertAndDeliver } = await import('./lib/convert')
      await convertAndDeliver(undefined, 'pdf', 'open')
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
    case 'install-cli':
      try {
        if (await platform.setCliInstalled(true)) {
          await platform.showMessage('Type writan . in Terminal to open the folder you’re in, or writan and a file’s name to open it.', 'The writan command is installed')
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
    case 'next-tab':
      ws.activateOffset(1)
      break
    case 'prev-tab':
      ws.activateOffset(-1)
      break
    case 'quit':
      // The Dock's Quit can arrive while Quit is already asking.
      if (quitting) break
      quitting = true
      try {
        if (await confirmDiscardAll()) {
          await installUpdate({ restart: false })
          await flushAnalytics({ final: true })
          await platform.quitApp()
        }
      } finally {
        quitting = false
      }
      break
    case 'check-updates':
      openUpdatePanel()
      break
    case 'install-update':
      if (await confirmDiscardAll()) {
        await installUpdate({ restart: true })
        // Still here, so the install failed: keep saving the session.
        sessionFrozen = false
        resumeRecovery()
      }
      break
  }
}

/** Walk through unsaved tabs (like macOS “Review Changes”). Returns false if the user cancels. */
async function confirmDiscardAll(): Promise<boolean> {
  persistSession()
  sessionFrozen = true
  // Autosaved tabs just save; only the rest need asking about.
  await flushAutosave()
  for (const tab of useWorkspace.getState().tabs) {
    // Someone else's shared document: theirs to save, once they have what was done here, even
    // when nothing looks unsaved (an undo back to the start can still be on its way).
    const guest = collabHooks.keeper(tab.id) !== null
    if (guest && (await collabHooks.settled(tab.id))) continue
    if (!guest && !useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.dirty) continue
    useWorkspace.getState().activate(tab.id)
    const choice = await platform.askSaveChanges(tab.title)
    if (choice === 'cancel' || (choice === 'save' && (!(await useWorkspace.getState().save(tab.id)) || useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.dirty))) {
      sessionFrozen = false
      return false
    }
  }
  // Every unsaved tab was saved or discarded on purpose: nothing to bring back next launch.
  await discardRecovery()
  return true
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
    case 'export-markdown':
      // A picture's Markdown needs OCR, which runs from the Convert dialog where it can be cancelled.
      return !!tab && !usesOcr(tab.kind, 'md') && targetsForKind(tab.kind).some((t) => t.format === 'md')
    case 'export-pdf':
      return !!tab && targetsForKind(tab.kind).some((t) => t.format === 'pdf')
    case 'bundle-pdf':
      return ws.tabs.some((t) => canIncludeInPdfBundle(t.kind))
    case 'revert':
    case 'reveal':
      return !!tab?.path && !tab.path.startsWith('browser:')
    case 'reopen-tab':
      return ws.closedPaths.length > 0
    case 'toggle-left':
    case 'toggle-right':
      return !!tab
    case 'install-update':
      return false
    case 'version-history':
      return !!tab
    case 'share':
      return !!tab && canShare(tab.id)
    case 'split-view':
      return !!ws.split || (!!tab && SPLIT_KINDS.has(tab.kind))
    case 'close-folder':
      return !!useFolder.getState().root
    case 'install-cli':
      return platform.isTauri && platform.isMac
  }
  return true
}

/** Commands that only mean something in some editors; elsewhere the key goes to the document (Ctrl+E centers text in Word). */
export function editorHandles(command: string) {
  const editor = getEditor(useWorkspace.getState().activeId)
  if (command.startsWith('view-')) return !!editor?.viewMode
  if (command.startsWith('zoom-')) return !!editor?.zoom
  // A plugin without its own find or print keeps the keys for itself.
  if (command === 'find') return !!editor?.find
  if (command === 'replace') return !!editor?.replace
  if (command === 'print') return !!editor?.print
  if (command === 'ocr-document') return !!editor?.actions?.[command]
  return true
}

export default function App() {
  const dropHover = useWorkspace((s) => s.dropHover)
  const settingsOpen = useSettings((s) => s.open)
  const setupOpen = useSetup((s) => s.open)
  const newFileOpen = useNewFile((s) => s.open)
  const convertOpen = useConvertDialog((s) => s.open)
  const paletteOpen = usePalette((s) => s.open)
  const historyOpen = useVersionHistory((s) => !!s.tabId)
  const themeEditorOpen = useThemeEditor((s) => !!s.session)
  const shareJoining = useSharePanel((s) => s.joining)
  const texOffer = useTex((s) => s.offer)
  const texRemoval = useTex((s) => !!s.removal)
  const focus = useFocus((s) => s.on)
  const dim = useFocus(dimming)
  const typewriter = useFocus((s) => s.typewriter)
  const explorer = useFolder((s) => !!s.root && s.visible)
  const started = useRef(false)
  /** The last session is open again: opens from Finder or the command line can go ahead. */
  const restored = useRef(false)

  // Startup: restore last session, then open anything Finder handed us.
  useEffect(() => {
    const unlisteners: Promise<() => void>[] = []
    const drainPending = async () => {
      const paths = await platform.takePendingOpens()
      if (!paths.length) return
      // Opened from Finder or the command line: show it, not whatever was covering the window.
      useSettings.getState().setOpen(false)
      usePalette.getState().setOpen(false)
      useNewFile.getState().setOpen(false)
      useVersionHistory.getState().show(null)
      await useWorkspace.getState().openPaths(paths)
    }
    // Windows starts Writan once for each file picked in File Explorer, so pictures opened together
    // arrive one by one, the first even before Writan has started: wait for the rest, so they open
    // as one group.
    let drainTimer: ReturnType<typeof setTimeout> | undefined
    const openRequested = () => {
      // Startup opens what's waiting once the session is back.
      if (!restored.current) return
      if (!platform.isWindows) return void drainPending()
      clearTimeout(drainTimer)
      drainTimer = setTimeout(() => void drainPending(), 300)
    }
    if (!started.current) {
      started.current = true
      void (async () => {
        // Plugins first: a restored tab may need one.
        await startPlugins()
        await restoreSession()
        appLaunched()
        restored.current = true
        if (platform.isWindows) openRequested()
        else await drainPending()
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
      platform.onCloseRequested(async () => {
        if (!(await confirmDiscardAll())) return false
        await installUpdate({ restart: false })
        await flushAnalytics({ final: true })
        return true
      }),
    )
    // Shortcuts changed in Settings: the menu is built with the defaults.
    void syncMenu()
    const stopUpdateChecks = startUpdateChecks()
    void resetNative()
    // AI agents connect through Writan's MCP server when Settings › AI lets them.
    let disposed = false
    let stopAgents: (() => void) | undefined
    void import('./collab/agents/bridge').then((m) => {
      if (!disposed) stopAgents = m.followAiSettings(useAi)
    })
    const stopAnalytics = startAnalytics()
    const stopAutosave = startAutosave()
    const stopRecovery = startRecovery()
    const stopFolderPalette = startFolderPalette()
    // Recent files and folders expire after the days Settings › General allows.
    pruneRecents()
    const pruneTimer = window.setInterval(pruneRecents, 3_600_000)
    const stopPruneOnChange = useSettings.subscribe((s, prev) => s.recentDays !== prev.recentDays && pruneRecents())
    return () => {
      disposed = true
      clearTimeout(drainTimer)
      window.clearInterval(pruneTimer)
      stopPruneOnChange()
      stopUpdateChecks()
      stopAgents?.()
      stopAnalytics()
      stopAutosave()
      stopRecovery()
      stopFolderPalette()
      unlisteners.forEach((u) => void u.then((fn) => fn()))
    }
  }, [])

  // Keyboard: ⌘1–⌘9 everywhere; app shortcuts the Mac menu bar would handle, on Windows and in a
  // browser; and editor shortcuts (see state/shortcuts.ts, which Settings can change).
  // Capture phase, so an editor that swallows keys can't eat Save or Close Tab.
  useEffect(() => {
    const menuOwnsShortcuts = platform.isTauri && platform.isMac
    const onKey = (e: KeyboardEvent) => {
      if (useSettings.getState().open || useSetup.getState().open || useNewFile.getState().open || useVersionHistory.getState().tabId || useSharePanel.getState().joining) return
      // The palette answers its own keys; its shortcut still closes it.
      if (usePalette.getState().open && keysFromEvent(e) !== keysFor('command-palette')) return
      const mod = platform.isMac ? e.metaKey : e.ctrlKey
      if (mod && (platform.isMac || !e.metaKey) && /^Digit[1-9]$/.test(e.code) && !e.shiftKey && !e.altKey) {
        e.preventDefault()
        useWorkspace.getState().activateIndex(Number(e.code.slice(5)) - 1)
        return
      }
      const keys = keysFromEvent(e)
      if (!keys) return
      const ws = useWorkspace.getState()
      const kind = ws.tabs.find((t) => t.id === ws.activeId)?.kind
      const scope: Scope | null = kind === 'docx' || kind === 'pptx' ? kind : null
      const def = shortcutFor(keys, scope)
      const stop = () => {
        e.preventDefault()
        e.stopPropagation()
      }
      if (def?.scope === 'app') {
        // The Mac menu runs it. If an engine has its own use for these keys (⌘K, a link in Word), keep them from it.
        // A key with ⌃ but no ⌘ (Find and replace's ⌃H) that got this far went to the page, not the
        // menu, and would delete a character: run it here.
        if (menuOwnsShortcuts && !(keys.includes('⌃') && !keys.includes('⌘'))) {
          if (movedBuiltIn(keys, scope)) e.stopPropagation()
          return
        }
        if (!editorHandles(def.id)) return
        stop()
        void runCommand(def.id)
        return
      }
      // Editor shortcuts are for the document, not a field beside it (speaker notes, a comment box).
      if (e.target instanceof HTMLElement && e.target.closest('input, textarea, select') && !e.target.closest('[data-engine-input]')) return
      const editor = getEditor(ws.activeId)
      // An engine shortcut still on its own keys: the engine does it.
      if (def && engineKeysOf(def) !== keys) {
        const action = editor?.actions?.[def.id]
        if (action && action() !== false) stop()
        return
      }
      // An engine shortcut moved to other keys: its old ones do nothing now.
      if (!def && movedBuiltIn(keys, scope)) stop()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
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
      <div className="app-body">
        {explorer && (
          <Suspense fallback={null}>
            <Explorer />
          </Suspense>
        )}
        <EditorViews />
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
      <FocusMode />
      {shareJoining && (
        <Suspense fallback={null}>
          <JoinDialog />
        </Suspense>
      )}
      <Arrivals />
      <Dialogs />
      {dropHover && (
        <div className="drop-overlay">
          <div className="pill">Drop to open</div>
        </div>
      )}
    </div>
  )
}
