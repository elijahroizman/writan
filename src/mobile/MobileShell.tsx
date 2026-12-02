// The phone and tablet app's shell: a breadcrumb that opens the side tabs, the side tabs, and a
// floating pill for the document in front. The editors, panels and dialogs are the desktop's;
// mobile.css lays their panels out as sheets. See docs/internals/mobile.md.
import { BookOpen, Camera, ChevronRight, Folder, Hash, ListTree, MessageSquare, PanelLeft, PenLine, Plus, Redo2, Search, Settings, Share, Undo2, X } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from 'react'
import { PeerAvatar } from '../collab/cursors'
import { SHAREABLE, useCollab } from '../collab/session'
import { basename, dirname } from '../lib/platform'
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

export function MobileShell({ children }: { children: ReactNode }) {
  const activeId = useWorkspace((s) => s.activeId)
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId))
  const side = useMobile((s) => s.side)
  const camera = useMobile((s) => s.camera)
  const sheet = useOpenSheet(tab)
  const home = activeId === HOME_TAB_ID || !tab

  // Opening a document from the side tabs puts it in front and the tabs away.
  useEffect(() => setSide(false), [activeId])
  const shell = useRef<HTMLDivElement>(null)
  useSideSwipe(shell, !home)

  return (
    <div ref={shell} className="m-shell" data-side={side && !home ? '' : undefined} data-home={home ? '' : undefined}>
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

function Breadcrumb({ tab }: { tab: DocTab }) {
  const side = useMobile((s) => s.side)
  const folder = folderOf(tab.path)
  return (
    <div className="m-crumbs">
      <button type="button" className="m-crumb m-glass" aria-label={side ? 'Hide tabs' : 'Show tabs'} onClick={() => setSide(!side)}>
        <span className="m-crumb-toggle" data-on={side || undefined}>
          <PanelLeft size={18} />
        </span>
        {folder && (
          <>
            <span className="m-crumb-folder">
              <Folder size={15} />
              <span>{folder}</span>
            </span>
            <ChevronRight size={14} className="m-crumb-sep" />
          </>
        )}
        <span className="m-crumb-title">{tab.title}</span>
      </button>
      <People tab={tab} />
    </div>
  )
}

/** Who's in the document, or a share button. Opens Share as a sheet. */
function People({ tab }: { tab: DocTab }) {
  const state = useCollab((s) => s[tab.id])
  const openFor = useSharePanel((s) => s.tabId)
  const button = useRef<HTMLButtonElement>(null)
  if (!SHAREABLE.has(tab.kind) && !state) return null
  const on = state?.status === 'live' || state?.status === 'connecting'
  const peers = on ? state.peers : []
  return (
    <>
      <button ref={button} type="button" className="m-people m-glass" aria-label="Share" onClick={() => (openFor === tab.id ? closeSheets(tab) : openSheet(tab, 'share'))}>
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
}

/** The document's own tools in the pill, by kind. */
function toolsFor(tab: DocTab): Tool[] {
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
    case 'md':
      return [{ label: 'Edit or read', icon: <BookOpen size={19} />, onClick: () => getEditor(tab.id)?.viewMode?.('cycle') }, outline('Outline'), find]
    default:
      return [find]
  }
}

/** The desktop's floating bar, for a thumb: undo and redo, the document's own tools, and the camera. */
function Pill({ tab }: { tab: DocTab }) {
  return (
    <div className="m-pill-wrap">
      <div className="m-pill m-glass" role="toolbar" aria-label="Document">
        <button type="button" aria-label="Undo" onClick={() => run(tab.id, 'undo')}>
          <Undo2 size={19} />
        </button>
        <button type="button" aria-label="Redo" onClick={() => run(tab.id, 'redo')}>
          <Redo2 size={19} />
        </button>
        <i className="m-sep" />
        {toolsFor(tab).map((t) => (
          <button key={t.label} type="button" aria-label={t.label} onClick={t.onClick}>
            {t.icon}
          </button>
        ))}
        <i className="m-sep" />
        <button type="button" aria-label="Scan" className="m-accent" onClick={openCamera}>
          <Camera size={19} />
        </button>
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
  const [busy, setBusy] = useState(false)
  const actions = [
    { label: 'New', icon: <Plus size={22} />, run: () => useNewFile.getState().setOpen(true) },
    {
      label: 'Open',
      icon: <Folder size={21} />,
      run: async () => {
        if (busy) return
        setBusy(true)
        try {
          await useWorkspace.getState().openDialog()
        } finally {
          setBusy(false)
        }
      },
    },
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
