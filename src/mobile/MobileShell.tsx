// The phone and tablet app's shell: a breadcrumb that opens the side tabs, the side tabs, and a
// floating pill for the document in front. The editors, panels and dialogs are the desktop's;
// mobile.css lays their panels out as sheets. See docs/internals/mobile.md.
import { Camera, CloudAlert, CloudCheck, CloudUpload, Folder, Hash, ListTree, LoaderCircle, MessageSquare, PanelLeft, PenLine, Plus, Redo2, Search, Settings, Share, SquarePen, Undo2, X } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from 'react'
import { PeerAvatar } from '../collab/cursors'
import { SHAREABLE, useCollab } from '../collab/session'
import { autosaveBlock, useAutosaveStatus } from '../lib/autosave'
import { basename, dirname, showError, showMessage } from '../lib/platform'
import { useNewFile, useSharePanel, showJoinDialog } from '../state/modals'
import { useSettings } from '../state/settings'
import { getEditor, HOME_TAB_ID, useWorkspace, type DocTab } from '../state/workspace'
import type { DocKind } from '../lib/kinds'
import { KINDS } from '../lib/kinds'
import { KindIcon, Logo } from '../components/ui'
import { useMobile } from './store'
import './mobile.css'

const MobileCamera = lazy(() => import('./MobileCamera'))
const SharePanel = lazy(() => import('../components/Share').then((m) => ({ default: m.SharePanel })))

export { useMobile }
/** Lets go of the document's text field, so its keyboard and editing menu don't come up over the side tabs or the camera. */
const release = () => (document.activeElement as HTMLElement | null)?.blur?.()
const setSide = (side: boolean) => {
  if (side) release()
  useMobile.setState({ side })
}
export const openCamera = () => {
  release()
  useMobile.setState({ camera: true, side: false })
}

/** The folder a file is in, as the breadcrumb shows it. */
function folderOf(path: string | null): string | null {
  // Content URIs (Android) and files read through the system picker (browser:…) have no folder to show.
  if (!path || /^[a-z]+:/i.test(path)) return null
  const dir = basename(dirname(path))
  return dir || null
}

function KindChip({ kind }: { kind: DocKind }) {
  const color = KINDS[kind]?.color ?? 'var(--kind-txt)'
  return (
    <span className="m-kind" style={{ color, background: `color-mix(in srgb, ${color} 20%, transparent)` }}>
      <KindIcon kind={kind} size={16} />
    </span>
  )
}

/** Which of the document's sheets is open: its sidebar, its inspector or Share. One at a time. */
function useOpenSheet(tab: DocTab | undefined): 'left' | 'right' | 'share' | null {
  const left = useWorkspace((s) => !!tab && s.leftOpen[tab.kind])
  const right = useWorkspace((s) => !!tab && s.rightOpen[tab.kind])
  const share = useSharePanel((s) => !!tab && s.tabId === tab.id)
  return share ? 'share' : right ? 'right' : left ? 'left' : null
}

/** Closes the document's sheets: its sidebar, inspector and Share. */
function closeSheets(tab: DocTab) {
  const ws = useWorkspace.getState()
  if (ws.leftOpen[tab.kind]) ws.toggleLeft(tab.kind, tab.id)
  if (ws.rightOpen[tab.kind]) ws.toggleRight(tab.kind, tab.id)
  if (useSharePanel.getState().tabId) useSharePanel.setState({ tabId: null })
}

/** Opens one of the document's sheets, closing whichever was open. */
function openSheet(tab: DocTab, sheet: 'left' | 'right' | 'share', inspectorTab: string | null = null) {
  closeSheets(tab)
  const ws = useWorkspace.getState()
  useMobile.setState({ inspectorTab })
  if (sheet === 'left') ws.toggleLeft(tab.kind, tab.id)
  else if (sheet === 'right') ws.toggleRight(tab.kind, tab.id)
  else useSharePanel.setState({ tabId: tab.id })
}

/** Starts a comment on the selection and shows the inspector on Comments, where it's written. */
function comment(tab: DocTab) {
  // The inspector stays if it's open; the outline and Share make way for it.
  const ws = useWorkspace.getState()
  if (ws.leftOpen[tab.kind]) ws.toggleLeft(tab.kind, tab.id)
  if (useSharePanel.getState().tabId) useSharePanel.setState({ tabId: null })
  // Through null, so asking for Comments again still switches to it.
  useMobile.setState({ inspectorTab: null })
  useMobile.setState({ inspectorTab: 'Comments' })
  run(tab.id, 'docx.comment')
}

/** Where the selection or the caret is in the document in front: Word draws its own (Pages.tsx); other editors use the page's. */
function selectionRect(): DOMRect | null {
  const view = document.querySelector('.m-views .view[data-active="true"]') ?? document.querySelector('.m-views')
  if (!view) return null
  const seen = (r: DOMRect) => r.width > 0 || r.height > 0
  const sel = [...view.querySelectorAll('.wp-sel')].map((e) => e.getBoundingClientRect()).filter(seen)
  if (sel.length) {
    // Its end, where the caret is: the part that should stay in view.
    return sel.reduce((a, b) => (b.bottom > a.bottom ? b : a))
  }
  for (const el of view.querySelectorAll('.wp-caret, .wp-input')) {
    const r = el.getBoundingClientRect()
    if (seen(r)) return r
  }
  const range = window.getSelection()?.rangeCount ? window.getSelection()!.getRangeAt(0) : null
  if (range && view.contains(range.endContainer)) {
    const r = range.getBoundingClientRect()
    if (seen(r)) return r
  }
  // A focused field, but not a focused scroll area or page: keeping those "in sight" would only
  // scroll the document up whenever a sheet opens.
  const active = document.activeElement
  if (active instanceof HTMLElement && active !== document.body && view.contains(active)) {
    const r = active.getBoundingClientRect()
    if (r.height < innerHeight / 2) return r
  }
  return null
}

/** The nearest box around `el` that scrolls up and down. */
function scroller(el: Element | null): HTMLElement | null {
  for (let e = el?.parentElement; e; e = e.parentElement) {
    const y = getComputedStyle(e).overflowY
    if ((y === 'auto' || y === 'scroll') && e.scrollHeight > e.clientHeight) return e
  }
  return null
}

/** What scrolls the document at `rect`: what's drawn there, or the editor's own scroller. Before a sheet covers it. */
function scrollerAt(rect: DOMRect): HTMLElement | null {
  const view = document.querySelector('.m-views .view[data-active="true"]')
  const hit = document.elementFromPoint(rect.left + 1, Math.max(0, Math.min(rect.top + 1, innerHeight - 1)))
  return (hit && view?.contains(hit) ? scroller(hit) : null) ?? scroller(view?.querySelector('.docx-viewport > *, .sg-scroller > *, .pdf-container > *, .md-preview > *, .cm-scroller > *') ?? null)
}

/**
 * When a sheet comes up over the document, the selection (or the caret) moves up above it, so
 * what Format changes stays in sight. A panel at the side (an iPhone on its side) covers none.
 */
function useKeepSelectionInView(sheet: ReturnType<typeof useOpenSheet>) {
  // Where the selection was when the pill was pressed: the press takes the focus from the
  // document, and Word hides its caret once it has none.
  const pressed = useRef<{ rect: DOMRect; scrolls: HTMLElement | null; time: number } | null>(null)
  useEffect(() => {
    const down = (e: PointerEvent) => {
      if (!(e.target instanceof Element) || !e.target.closest('.m-pill, .m-crumb-end')) return
      const rect = selectionRect()
      pressed.current = rect ? { rect, scrolls: scrollerAt(rect), time: Date.now() } : null
    }
    window.addEventListener('pointerdown', down, true)
    return () => window.removeEventListener('pointerdown', down, true)
  }, [])
  useEffect(() => {
    if (!sheet) return
    let frame = requestAnimationFrame(() => {
      // A frame later, once the sheet has its height.
      frame = requestAnimationFrame(() => {
        const panel = document.querySelector(sheet === 'share' ? '.share-panel' : sheet === 'left' ? '.workbench > .pane.left' : '.workbench > .pane.right')
        const top = panel?.getBoundingClientRect().top ?? innerHeight
        if (top < innerHeight / 3) return
        const recent = pressed.current && Date.now() - pressed.current.time < 3000 ? pressed.current : null
        pressed.current = null
        const at = recent?.rect ?? selectionRect()
        if (!at || at.bottom < top - 16 || at.top > innerHeight) return
        const scrolls = recent?.scrolls ?? scrollerAt(at)
        scrolls?.scrollBy({ top: at.bottom - top + 48, behavior: 'smooth' })
      })
    })
    return () => cancelAnimationFrame(frame)
  }, [sheet])
}

/** How far from the screen's left edge a swipe has to start to bring the side tabs out. */
const EDGE = 24

/**
 * Swiping in from the left edge brings the side tabs out, and swiping left puts them away. The
 * tabs follow the finger (--m-open, 0 to 1, on the shell) and settle open or closed when it lifts,
 * by how far they got and how fast the finger moved.
 */
function useSideSwipe(shell: React.RefObject<HTMLDivElement | null>, enabled: boolean) {
  useEffect(() => {
    const el = shell.current
    if (!enabled || !el) return
    let start: { x: number; y: number; t: number; open: boolean } | null = null
    let dragging = false
    let progress = 0
    // The finger's last two positions, for its speed when it lifts.
    let last = { x: 0, t: 0 }
    let before = { x: 0, t: 0 }
    const blocked = () => useMobile.getState().camera || !!document.querySelector('.modal-backdrop, .ms, .m-sheet-scrim')
    const down = (e: TouchEvent) => {
      if (e.touches.length !== 1 || blocked()) return
      const t = e.touches[0]
      const open = useMobile.getState().side
      if (!open && t.clientX > EDGE) return
      start = { x: t.clientX, y: t.clientY, t: e.timeStamp, open }
      last = before = { x: t.clientX, t: e.timeStamp }
    }
    const move = (e: TouchEvent) => {
      if (!start) return
      const t = e.touches[0]
      const dx = t.clientX - start.x
      const dy = t.clientY - start.y
      if (!dragging) {
        if (Math.abs(dx) < 8 && Math.abs(dy) < 8) return
        // Scrolling, or a swipe the wrong way: not ours.
        if (Math.abs(dy) > Math.abs(dx) || (start.open ? dx > 0 : dx < 0)) {
          start = null
          return
        }
        dragging = true
        if (!start.open) release()
        el.dataset.dragging = ''
      }
      e.preventDefault()
      const width = el.querySelector('.m-side')?.getBoundingClientRect().width || 320
      progress = Math.min(1, Math.max(0, (start.open ? 1 : 0) + dx / width))
      el.style.setProperty('--m-open', String(progress))
      before = last
      last = { x: t.clientX, t: e.timeStamp }
    }
    const up = (e: TouchEvent) => {
      const began = start
      start = null
      if (!began || !dragging) return
      dragging = false
      // Points per millisecond over the last move; a finger that stopped before lifting has none.
      const speed = e.timeStamp - last.t > 100 ? 0 : (last.x - before.x) / Math.max(1, last.t - before.t)
      const open = Math.abs(speed) > 0.4 ? speed > 0 : progress > 0.5
      // Set the end state before handing back to the transition, so nothing flashes between.
      el.toggleAttribute('data-side', open)
      delete el.dataset.dragging
      el.style.removeProperty('--m-open')
      setSide(open)
    }
    window.addEventListener('touchstart', down, { passive: true, capture: true })
    window.addEventListener('touchmove', move, { passive: false, capture: true })
    window.addEventListener('touchend', up, { capture: true })
    window.addEventListener('touchcancel', up, { capture: true })
    return () => {
      window.removeEventListener('touchstart', down, { capture: true })
      window.removeEventListener('touchmove', move, { capture: true })
      window.removeEventListener('touchend', up, { capture: true })
      window.removeEventListener('touchcancel', up, { capture: true })
    }
  }, [shell, enabled])
}

/**
 * Whether the keyboard is up (data-keyboard on the root, which hides the pill), and how much of the
 * page's bottom it covers (--m-keyboard), so a sheet with a field (Join) can sit on top of it. iOS
 * doesn't shrink the page for the keyboard; it shrinks the visual viewport. A web view that does
 * shrink the page (Android) covers nothing, but the page is then shorter than it was.
 */
function useKeyboardInset() {
  useEffect(() => {
    const vv = window.visualViewport
    if (!vv) return
    const root = document.documentElement
    // The page's full height in each orientation, before any keyboard took some.
    const tallest = { portrait: 0, landscape: 0 }
    const update = () => {
      const side = window.innerWidth > window.innerHeight ? 'landscape' : 'portrait'
      tallest[side] = Math.max(tallest[side], window.innerHeight)
      const covered = Math.max(0, Math.round(window.innerHeight - vv.height - vv.offsetTop))
      // Less than a keyboard is the page settling or a toolbar, not a keyboard.
      const up = tallest[side] - vv.height > 120
      root.style.setProperty('--m-keyboard', `${up ? covered : 0}px`)
      root.toggleAttribute('data-keyboard', up)
    }
    update()
    vv.addEventListener('resize', update)
    vv.addEventListener('scroll', update)
    return () => {
      vv.removeEventListener('resize', update)
      vv.removeEventListener('scroll', update)
      root.style.removeProperty('--m-keyboard')
      root.removeAttribute('data-keyboard')
    }
  }, [])
}

/**
 * Which side the Dynamic Island or the notch is on when the phone is on its side (data-island on the
 * root, left or right), so the document's panels can run to the other side's edge. iOS keeps both
 * sides clear by the same amount (env(safe-area-inset-*)), so only the rotation tells them apart.
 */
function useIslandSide() {
  useEffect(() => {
    const root = document.documentElement
    const update = () => {
      let side: 'left' | 'right' | null = null
      if (innerWidth > innerHeight) {
        // The browser preview draws the island at the left (mobile.css).
        if (root.dataset.preview) side = 'left'
        else {
          // 90: turned anticlockwise, so the phone's top, with the island, is at the left.
          const legacy = (window as { orientation?: number }).orientation
          const angle = typeof legacy === 'number' ? legacy : screen.orientation?.angle === 270 ? -90 : (screen.orientation?.angle ?? 0)
          side = angle === 90 ? 'left' : angle === -90 ? 'right' : null
        }
      }
      if (side) root.dataset.island = side
      else delete root.dataset.island
    }
    update()
    window.addEventListener('resize', update)
    window.addEventListener('orientationchange', update)
    return () => {
      window.removeEventListener('resize', update)
      window.removeEventListener('orientationchange', update)
      delete root.dataset.island
    }
  }, [])
}

export function MobileShell({ children }: { children: ReactNode }) {
  useKeyboardInset()
  useIslandSide()
  const activeId = useWorkspace((s) => s.activeId)
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId))
  const side = useMobile((s) => s.side)
  const camera = useMobile((s) => s.camera)
  const sheet = useOpenSheet(tab)
  const home = activeId === HOME_TAB_ID || !tab
  useKeepSelectionInView(home ? null : sheet)

  // Opening a document from the side tabs puts it in front and the tabs away.
  useEffect(() => setSide(false), [activeId])
  const shell = useRef<HTMLDivElement>(null)
  useSideSwipe(shell, !home)

  return (
    <div ref={shell} className="m-shell" data-side={side && !home ? '' : undefined} data-home={home ? '' : undefined} data-sheet={sheet && !home ? '' : undefined}>
      <div className="m-views">{children}</div>
      {home ? (
        <MobileStart />
      ) : (
        <>
          <Breadcrumb tab={tab} />
          {/* A sheet takes the pill's place; a tap outside the sheet closes it. */}
          {sheet ? <div className="m-sheet-scrim" onClick={() => closeSheets(tab)} /> : <Pill tab={tab} />}
          {/* Always there, so the editor fades as the tabs come out; it only takes taps while they're out. */}
          <div className="m-scrim" onClick={() => setSide(false)} />
          <SideTabs open={side} />
        </>
      )}
      {camera && (
        <Suspense fallback={null}>
          <MobileCamera onClose={() => useMobile.setState({ camera: false })} />
        </Suspense>
      )}
    </div>
  )
}

/** The document's name. Its folder is in the side tabs, so the name gets the room. */
function Breadcrumb({ tab }: { tab: DocTab }) {
  const side = useMobile((s) => s.side)
  return (
    <div className="m-crumbs">
      <button type="button" className="m-crumb m-glass" aria-label={side ? 'Hide tabs' : 'Show tabs'} onClick={() => setSide(!side)}>
        <span className="m-crumb-toggle" data-on={side || undefined}>
          <PanelLeft size={18} />
        </span>
        <span className="m-crumb-title">{tab.title}</span>
      </button>
      <CrumbEnd tab={tab} />
    </div>
  )
}

/** The breadcrumb's right end: whether the document is saved, and Share, in one piece of glass. */
function CrumbEnd({ tab }: { tab: DocTab }) {
  const shareable = useCollab((s) => SHAREABLE.has(tab.kind) || !!s[tab.id])
  // Empty, it hides (mobile.css).
  return (
    <div className="m-crumb-end m-glass">
      <SaveState tab={tab} />
      {shareable && <People tab={tab} />}
    </div>
  )
}

/**
 * Saving, at a glance. A document with changes autosave won't keep (a new one, a copy opened
 * from Files, or autosave off) shows Save; one autosave keeps shows a cloud while its changes
 * are on their way and a ticked cloud once they're saved.
 */
function SaveState({ tab }: { tab: DocTab }) {
  const autosave = useSettings((s) => s.autosave)
  const status = useAutosaveStatus((s) => s[tab.id])
  const guest = useCollab((s) => s[tab.id]?.role === 'guest')
  const [busy, setBusy] = useState(false)
  // A guest's changes go to the person sharing, who keeps the file.
  if (guest) return null
  const block = autosaveBlock(tab, autosave)
  const covered = !block
  const onDisk = !!tab.path && !tab.path.startsWith('browser:')
  const save = async () => {
    if (busy) return
    setBusy(true)
    try {
      await useWorkspace.getState().save(tab.id)
    } finally {
      setBusy(false)
    }
  }
  if (busy || (covered && status?.state === 'saving')) {
    return (
      <span className="m-save" role="status" aria-label="Saving">
        <LoaderCircle size={18} className="m-spin" />
      </span>
    )
  }
  if (covered && status?.state === 'error') {
    return (
      <button type="button" className="m-save" data-tone="error" aria-label="Couldn’t autosave" onClick={() => void showError(status.message ?? '', 'Couldn’t autosave')}>
        <CloudAlert size={19} />
      </button>
    )
  }
  if (tab.dirty && !covered) {
    return (
      <button type="button" className="m-save m-save-text" onClick={() => void save()}>
        Save
      </button>
    )
  }
  if (tab.dirty) {
    return (
      <span className="m-save" role="status" aria-label="Changes autosave">
        <CloudUpload size={19} />
      </span>
    )
  }
  if (!onDisk) return null
  return (
    <button
      type="button"
      className="m-save"
      aria-label="Saved"
      onClick={() => void showMessage(block ? `${block.message} Changes show Save until you save them.` : 'Changes save on their own a moment after you make them.', 'Saved')}
    >
      <CloudCheck size={19} />
    </button>
  )
}

/** Who's in the document, or a share button. Opens Share as a sheet. */
function People({ tab }: { tab: DocTab }) {
  const state = useCollab((s) => s[tab.id])
  const openFor = useSharePanel((s) => s.tabId)
  const button = useRef<HTMLButtonElement>(null)
  const on = state?.status === 'live' || state?.status === 'connecting'
  const peers = on ? state.peers : []
  return (
    <>
      <button ref={button} type="button" className="m-people" aria-label="Share" onClick={() => (openFor === tab.id ? closeSheets(tab) : openSheet(tab, 'share'))}>
        {peers.length ? (
          <span className="m-avatars">
            {peers.slice(0, 3).map((p) => (
              <PeerAvatar key={p.client} peer={p} />
            ))}
          </span>
        ) : (
          <Share size={18} />
        )}
      </button>
      {openFor === tab.id && (
        <Suspense fallback={null}>
          <SharePanel tabId={tab.id} anchor={button} />
        </Suspense>
      )}
    </>
  )
}

function run(tabId: string, action: string) {
  getEditor(tabId)?.actions?.[action]?.()
}

interface Tool {
  label: string
  icon: ReactNode
  onClick: () => void
  /** A tool that's on, such as Markdown's source. */
  on?: boolean
}

/** Which view a Markdown document shows: its page (read) or its source (write). Read off its editor's class. */
function useMarkdownView(tab: DocTab): string | null {
  const [view, setView] = useState<string | null>(null)
  useEffect(() => {
    if (tab.kind !== 'md') return
    let split: Element | null = null
    const read = () => setView(split?.className.match(/\bmode-(\w+)/)?.[1] ?? null)
    const observer = new MutationObserver(read)
    // The editor may still be loading: wait for its page to show.
    const find = () => {
      split = document.querySelector(`.view[data-report-tab="${CSS.escape(tab.id)}"] .md-split`)
      if (!split) return false
      observer.disconnect()
      observer.observe(split, { attributes: true, attributeFilter: ['class'] })
      read()
      return true
    }
    let timer = 0
    const poll = () => {
      if (!find()) timer = window.setTimeout(poll, 250)
    }
    poll()
    return () => {
      clearTimeout(timer)
      observer.disconnect()
    }
  }, [tab.id, tab.kind])
  return view
}

/** The document's own tools in the pill, by kind. */
function toolsFor(tab: DocTab, mdView: string | null): Tool[] {
  const format = { label: 'Format', icon: <span className="m-aa">Aa</span>, onClick: () => openSheet(tab, 'right') }
  const insert = { label: 'Insert', icon: <Plus size={20} />, onClick: () => openSheet(tab, 'right', 'Insert') }
  const outline = (label: string) => ({ label, icon: <ListTree size={19} />, onClick: () => openSheet(tab, 'left') })
  const find = { label: 'Find', icon: <Search size={19} />, onClick: () => getEditor(tab.id)?.find?.() }
  switch (tab.kind) {
    case 'docx':
      // No room for + as well: Insert is a tab under Aa.
      return [format, outline('Outline'), find, { label: 'Comment', icon: <MessageSquare size={19} />, onClick: () => comment(tab) }]
    case 'pptx':
      return [format, insert, outline('Slides'), find]
    case 'xlsx':
    case 'csv':
      return [format, outline('Sheets'), find]
    case 'pdf':
      return [{ label: 'Tools', icon: <PenLine size={19} />, onClick: () => openSheet(tab, 'right') }, outline('Pages'), find]
    case 'md': {
      // Read or edit the source, nothing in between on a phone: the button is on while editing.
      const editing = mdView === 'write'
      return [{ label: 'Edit or read', icon: <SquarePen size={19} />, on: editing, onClick: () => getEditor(tab.id)?.viewMode?.(editing ? 'read' : 'write') }, outline('Outline'), find]
    }
    case 'image':
      // A picture has no text to find; its tools are its own.
      return []
    default:
      return [find]
  }
}

/** The desktop's floating bar, for a thumb: undo and redo, and the document's own tools. Scan is in the side tabs and on Home. */
function Pill({ tab }: { tab: DocTab }) {
  const tools = toolsFor(tab, useMarkdownView(tab))
  return (
    <div className="m-pill-wrap">
      <div className="m-pill m-glass" role="toolbar" aria-label="Document">
        <button type="button" aria-label="Undo" onClick={() => run(tab.id, 'undo')}>
          <Undo2 size={19} />
        </button>
        <button type="button" aria-label="Redo" onClick={() => run(tab.id, 'redo')}>
          <Redo2 size={19} />
        </button>
        {tools.length > 0 && <i className="m-sep" />}
        {tools.map((t) => (
          <button key={t.label} type="button" aria-label={t.label} aria-pressed={t.on ?? undefined} data-on={t.on || undefined} onClick={t.onClick}>
            {t.icon}
          </button>
        ))}
      </div>
    </div>
  )
}

function TabRow({ tab, active }: { tab: DocTab; active: boolean }) {
  const live = useCollab((s) => s[tab.id]?.status === 'live')
  const guest = useCollab((s) => s[tab.id]?.role === 'guest')
  // A shared document says so, so two Untitled ones can be told apart.
  const sub = live ? (guest ? 'Shared with you' : 'Shared') : tab.dirty ? 'Edited' : (folderOf(tab.path) ?? KINDS[tab.kind]?.label)
  return (
    <div className="m-tab" data-active={active || undefined}>
      <button type="button" className="m-tab-main" onClick={() => useWorkspace.getState().activate(tab.id)}>
        <KindChip kind={tab.kind} />
        <span className="m-tab-text">
          <span className="m-tab-name">{tab.title}</span>
          <span className="m-tab-sub">
            {live && <i className="m-live" />}
            {sub}
          </span>
        </span>
      </button>
      <button type="button" className="m-tab-close" aria-label={`Close ${tab.title}`} onClick={() => void useWorkspace.getState().closeTab(tab.id)}>
        <X size={17} />
      </button>
    </div>
  )
}

/** Puts the side tabs away, then does `f`: what it opens shows on its own. */
const fromSide = (f: () => void) => () => {
  setSide(false)
  f()
}

function Footer() {
  return (
    <div className="m-foot">
      <button type="button" aria-label="New" onClick={fromSide(() => useNewFile.getState().setOpen(true))}>
        <Plus size={20} />
      </button>
      <button type="button" aria-label="Open" onClick={fromSide(() => void useWorkspace.getState().openDialog())}>
        <Folder size={19} />
      </button>
      <button type="button" aria-label="Join" onClick={fromSide(() => showJoinDialog())}>
        <Hash size={19} />
      </button>
      <button type="button" aria-label="Scan" className="m-accent" onClick={openCamera}>
        <Camera size={19} />
      </button>
      <button type="button" aria-label="Settings" onClick={fromSide(() => useSettings.getState().setOpen(true))}>
        <Settings size={19} />
      </button>
    </div>
  )
}

function SideTabs({ open }: { open: boolean }) {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const recents = useWorkspace((s) => s.recents)
  const openPaths = new Set(tabs.map((t) => t.path))
  return (
    <aside className="m-side" data-open={open || undefined} aria-label="Tabs" inert={!open}>
      <div className="m-side-head">
        <button type="button" className="m-side-logo" aria-label="Hide tabs" onClick={() => setSide(false)}>
          <Logo size={30} />
        </button>
        <span className="m-side-title">Writan</span>
      </div>
      <div className="m-side-scroll">
        <div className="m-label">
          <span>Open</span>
          <span>{tabs.length}</span>
        </div>
        {tabs.map((t) => (
          <TabRow key={t.id} tab={t} active={t.id === activeId} />
        ))}
        <RecentList recents={recents.filter((r) => !openPaths.has(r.path)).slice(0, 8)} />
      </div>
      <Footer />
    </aside>
  )
}

function RecentList({ recents }: { recents: { path: string; kind: DocKind }[] }) {
  if (!recents.length) return null
  return (
    <>
      <div className="m-label">
        <span>Recent</span>
      </div>
      {recents.map((r) => (
        <button key={r.path} type="button" className="m-file" onClick={() => void useWorkspace.getState().openPaths([r.path])}>
          <KindChip kind={r.kind} />
          <span className="m-file-name">{prettyName(r.path)}</span>
          <span className="m-file-where">{folderOf(r.path) ?? ''}</span>
        </button>
      ))}
    </>
  )
}

/** A content URI's last part is percent-encoded and may carry the provider's prefix. */
function prettyName(path: string) {
  const last = decodeURIComponent(basename(path))
  return last.replace(/^.*[:/]/, '')
}

/** Nothing open: New, Open, Join and Scan, then recent files. */
function MobileStart() {
  const recents = useWorkspace((s) => s.recents)
  const actions = [
    { label: 'New', icon: <Plus size={22} />, run: () => useNewFile.getState().setOpen(true) },
    // Every tap opens the picker afresh: one iOS never said was closed doesn't hold it up.
    { label: 'Open', icon: <Folder size={21} />, run: () => useWorkspace.getState().openDialog() },
    { label: 'Join', icon: <Hash size={21} />, run: () => showJoinDialog() },
    { label: 'Scan', icon: <Camera size={21} />, run: openCamera, accent: true },
  ]
  return (
    <div className="m-start">
      <div className="m-start-head">
        <Logo size={34} />
        <span className="m-start-title">Writan</span>
        <button type="button" className="m-icon-btn" aria-label="Settings" onClick={() => useSettings.getState().setOpen(true)}>
          <Settings size={19} />
        </button>
      </div>
      <div className="m-actions">
        {actions.map((a) => (
          <button key={a.label} type="button" className="m-action" data-accent={a.accent || undefined} onClick={() => void a.run()}>
            {a.icon}
            <span>{a.label}</span>
          </button>
        ))}
      </div>
      <div className="m-start-scroll">
        {recents.length ? (
          <RecentList recents={recents.slice(0, 30)} />
        ) : (
          <p className="m-empty">Documents you open show up here. Open one from Files, or join one someone shares with you.</p>
        )}
      </div>
    </div>
  )
}
