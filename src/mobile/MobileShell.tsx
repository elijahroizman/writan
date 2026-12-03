// The phone and tablet app's shell: a breadcrumb that opens the side tabs, the side tabs, and a
// floating pill for the document in front. The editors, panels and dialogs are the desktop's;
// mobile.css lays their panels out as sheets. See docs/internals/mobile.md.
import { Check, ChevronUp, CircleX, Ellipsis, FileText, FileWarning, Files, Folder, FolderOpen, LayoutGrid, ListTree, LoaderCircle, MessageSquare, PanelLeft, PenLine, PenTool, Play, Plus, Redo2, Replace, ScanLine, BookOpenText, Search, Settings, Share, Shrink, Smartphone, SquarePen, StickyNote, Undo2, Users, X, ZoomIn, ZoomOut } from 'lucide-react'
import { Fragment, lazy, Suspense, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { PeerAvatar } from '../collab/cursors'
import { SHAREABLE, useCollab } from '../collab/session'
import { autosaveBlock, useAutosaveStatus } from '../lib/autosave'
import { basename, dirname, showError, showMessage } from '../lib/platform'
import { useNewFile, useSharePanel, showJoinDialog } from '../state/modals'
import { useSettings } from '../state/settings'
import { getEditor, HOME_TAB_ID, useWorkspace, type DocTab, type RecentFile } from '../state/workspace'
import type { DocKind } from '../lib/kinds'
import { KINDS } from '../lib/kinds'
import { DocBadge, Logo } from '../components/ui'
import { useViewerState } from '../plugins/viewerState'
import type { ViewerState } from '../plugins/api'
import { hasNative, shareFile } from './native'
import { isSoloSection, useHistory, useLightTheme, useMobile } from './store'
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

/** Which of the document's sheets is open: its sidebar, its inspector or Share. One at a time. */
function useOpenSheet(tab: DocTab | undefined): 'left' | 'right' | 'share' | null {
  // PowerPoint has no side panel on a phone (the filmstrip navigates), so a stored leftOpen from an
  // older version or a preview URL opens nothing.
  const left = useWorkspace((s) => !!tab && tab.kind !== 'pptx' && s.leftOpen[tab.kind])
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

/** Toggles a document sheet: tapping the active tool closes its sheet instead of reopening it. */
function toggleSheet(tab: DocTab, sheet: 'left' | 'right', inspectorTab: string | null = null) {
  const ws = useWorkspace.getState()
  const already =
    (sheet === 'left' && ws.leftOpen[tab.kind] && !useSharePanel.getState().tabId) ||
    (sheet === 'right' &&
      ws.rightOpen[tab.kind] &&
      !useSharePanel.getState().tabId &&
      // Format closes Format; on a section that's a sheet of its own (Comments) it switches to Format.
      (inspectorTab ? useMobile.getState().inspectorTab === inspectorTab : !isSoloSection(tab.kind, useMobile.getState().inspectorTab)))
  if (already) return closeSheets(tab)
  openSheet(tab, sheet, inspectorTab)
}

/** Whether the phone is currently held sideways (landscape). */
function useLandscapePhone() {
  const [landscape, setLandscape] = useState(() => document.documentElement.dataset.mobile === 'phone' && innerWidth > innerHeight)
  useEffect(() => {
    const update = () => setLandscape(document.documentElement.dataset.mobile === 'phone' && innerWidth > innerHeight)
    update()
    window.addEventListener('resize', update)
    window.addEventListener('orientationchange', update)
    return () => {
      window.removeEventListener('resize', update)
      window.removeEventListener('orientationchange', update)
    }
  }, [])
  return landscape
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
  // Nothing selected to comment on: the comments, to read them.
  if (getEditor(tab.id)?.actions?.['docx.comment']?.() === false && !ws.rightOpen[tab.kind]) ws.toggleRight(tab.kind, tab.id)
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
  const curCell = view.querySelector('.sg-cur')
  if (curCell) {
    const r = curCell.getBoundingClientRect()
    if (seen(r)) return r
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
      // A row swipes on its own, to close its document.
      if (open && e.target instanceof Element && e.target.closest('[data-swipe-row], .m-menu-layer')) return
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

/** Sheets that come up from the bottom: the document's, Share's, and New's and Join's. */
const SHEETS = '.workbench > .pane.left, .workbench > .pane.right, .share-panel, .modal-backdrop > .new-file, .modal-backdrop > .share-join'

/**
 * Dragging a sheet down by its grabber or title puts it away, as on iOS; let go early and it
 * springs back. Only sheets at the bottom edge (sideways, floating just above it): sideways the
 * document's own are panels.
 */
function useSheetDrag(tab: DocTab | undefined) {
  const tabRef = useRef(tab)
  tabRef.current = tab
  useEffect(() => {
    let drag: { el: HTMLElement; y: number; x: number; t: number; dy: number; moving: boolean } | null = null
    const down = (e: TouchEvent) => {
      if (e.touches.length !== 1 || !(e.target instanceof Element)) return
      const el = e.target.closest<HTMLElement>(SHEETS)
      if (!el || e.target.closest('input, textarea, select, [contenteditable]')) return
      const rect = el.getBoundingClientRect()
      const t = e.touches[0]
      // Its top: the grabber and the title row. On the bottom edge, or floating just above it (sideways).
      if (rect.bottom < innerHeight - 16 || t.clientY - rect.top > 56) return
      if (innerWidth > innerHeight && el.matches('.workbench > .pane')) return
      drag = { el, y: t.clientY, x: t.clientX, t: e.timeStamp, dy: 0, moving: false }
    }
    const move = (e: TouchEvent) => {
      if (!drag) return
      const t = e.touches[0]
      const dy = t.clientY - drag.y
      if (!drag.moving) {
        if (Math.abs(dy) < 6 && Math.abs(t.clientX - drag.x) < 6) return
        if (dy <= 0 || Math.abs(t.clientX - drag.x) > dy) {
          drag = null
          return
        }
        drag.moving = true
      }
      e.preventDefault()
      drag.dy = Math.max(0, dy)
      drag.el.style.transition = 'none'
      drag.el.style.transform = `translateY(${drag.dy}px)`
    }
    const up = (e: TouchEvent) => {
      const d = drag
      drag = null
      if (!d?.moving) return
      const speed = d.dy / Math.max(1, e.timeStamp - d.t)
      const away = d.dy > Math.min(120, d.el.offsetHeight / 3) || speed > 0.6
      d.el.style.transition = 'transform 0.24s cubic-bezier(0.2, 0.8, 0.2, 1)'
      d.el.style.transform = away ? 'translateY(100%)' : ''
      if (!away) return
      window.setTimeout(() => {
        const current = tabRef.current
        if (d.el.matches('.workbench > .pane, .share-panel') && current) closeSheets(current)
        else d.el.querySelector<HTMLButtonElement>('.share-close')?.click()
        // If it's still there (Join, busy), it comes back.
        requestAnimationFrame(() => {
          d.el.style.transition = ''
          d.el.style.transform = ''
        })
      }, 200)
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
  }, [])
}

/**
 * The pill gets out of the way while you read, as Safari's bar does: scrolling down the document
 * hides it, and scrolling back up, reaching the end, or a tap brings it back (data-pill-hidden on
 * the shell). Only a finger's scrolling counts, not the editor's own (Find, a sheet opening).
 */
function usePillAutoHide(shell: React.RefObject<HTMLDivElement | null>, enabled: boolean) {
  useEffect(() => {
    const el = shell.current
    if (!enabled || !el) return
    let touched = 0
    const last = new WeakMap<EventTarget, number>()
    const show = (hidden: boolean) => el.toggleAttribute('data-pill-hidden', hidden)
    const touch = () => {
      touched = Date.now()
    }
    // Momentum keeps scrolling for a while after the finger lifts.
    const release = () => {
      touched = Date.now()
    }
    const scroll = (e: Event) => {
      const target = e.target
      if (!(target instanceof HTMLElement) || !target.closest('.m-views')) return
      // Sideways the pill is in the top row, the one part of the screen that never changes: it stays.
      if (innerWidth > innerHeight) return show(false)
      const top = target.scrollTop
      const before = last.get(target) ?? top
      last.set(target, top)
      if (Date.now() - touched > 1200) return
      const end = top + target.clientHeight >= target.scrollHeight - 24
      if (top < 40 || end) show(false)
      else if (top - before > 6) show(true)
      else if (before - top > 6) show(false)
    }
    window.addEventListener('touchmove', touch, { passive: true, capture: true })
    window.addEventListener('touchend', release, { passive: true, capture: true })
    window.addEventListener('scroll', scroll, { passive: true, capture: true })
    return () => {
      window.removeEventListener('touchmove', touch, { capture: true })
      window.removeEventListener('touchend', release, { capture: true })
      window.removeEventListener('scroll', scroll, { capture: true })
      show(false)
    }
  }, [shell, enabled])
}

/**
 * Keeps the floating pill out of the way when editing a Word table cell or text near the bottom
 * of the screen in portrait: scrolls the working row above the pill when possible, and tucks the
 * pill aside if the active caret or selection still sits across its band.
 */
function usePillClearance(shell: React.RefObject<HTMLDivElement | null>, enabled: boolean) {
  useEffect(() => {
    const el = shell.current
    if (!enabled || !el) return
    let frame = 0
    const check = () => {
      frame = 0
      if (innerWidth > innerHeight) {
        el.removeAttribute('data-pill-tucked')
        return
      }
      const pill = el.querySelector<HTMLElement>('.m-pill')
      const pillRect = pill?.getBoundingClientRect()
      if (!pillRect || !pillRect.height) return
      const at = selectionRect()
      if (!at) {
        el.removeAttribute('data-pill-tucked')
        return
      }
      const pillTop = innerHeight - (pillRect.height + 42)
      const inBand = at.bottom > pillTop - 10 && at.top < innerHeight
      if (!inBand) {
        el.removeAttribute('data-pill-tucked')
        return
      }
      const scrolls = scrollerAt(at)
      const need = Math.ceil(at.bottom - pillTop + 28)
      const room = scrolls ? Math.max(0, scrolls.scrollHeight - scrolls.clientHeight - scrolls.scrollTop) : 0
      if (scrolls && room >= need) {
        scrolls.scrollBy({ top: need, behavior: 'smooth' })
        el.removeAttribute('data-pill-tucked')
      } else {
        el.setAttribute('data-pill-tucked', '')
      }
    }
    const schedule = () => {
      cancelAnimationFrame(frame)
      frame = requestAnimationFrame(check)
    }
    const onScroll = () => {
      if (el.hasAttribute('data-pill-tucked')) schedule()
    }
    document.addEventListener('selectionchange', schedule)
    window.addEventListener('focusin', schedule, true)
    window.addEventListener('pointerup', schedule, true)
    window.addEventListener('keyup', schedule, true)
    window.addEventListener('scroll', onScroll, { passive: true, capture: true })
    return () => {
      cancelAnimationFrame(frame)
      document.removeEventListener('selectionchange', schedule)
      window.removeEventListener('focusin', schedule, true)
      window.removeEventListener('pointerup', schedule, true)
      window.removeEventListener('keyup', schedule, true)
      window.removeEventListener('scroll', onScroll, { capture: true })
      el.removeAttribute('data-pill-tucked')
    }
  }, [shell, enabled])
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
  usePillAutoHide(shell, !home)
  usePillClearance(shell, !home && !sheet && !side)
  useSheetDrag(home ? undefined : tab)
  // A new document, or a sheet closing, brings the pill back.
  useEffect(() => {
    shell.current?.removeAttribute('data-pill-hidden')
    shell.current?.removeAttribute('data-pill-tucked')
  }, [activeId, sheet])

  return (
    <div ref={shell} className="m-shell" data-side={side && !home ? '' : undefined} data-home={home ? '' : undefined} data-sheet={(!home && sheet) || undefined}>
      <div className="m-views">{children}</div>
      {home ? (
        <MobileStart />
      ) : (
        <>
          <Breadcrumb tab={tab} sheet={sheet} onUntuck={() => shell.current?.removeAttribute('data-pill-tucked')} />
          {/* A tap outside a sheet closes it. Upright, the sheet covers the pill (mobile.css);
              sideways, the pill stays in the top row beside the panel. */}
          {sheet && <div className="m-sheet-scrim" onClick={() => closeSheets(tab)} />}
          {/* Always there, so the editor fades as the tabs come out; it only takes taps while they're out. */}
          <div className="m-scrim" role="button" aria-label="Hide documents" aria-hidden={!side || undefined} tabIndex={side ? 0 : -1} onClick={() => setSide(false)} />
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

/**
 * The top row: the side tabs' toggle with the document's name, the pill (upright it floats at the
 * bottom; sideways it sits in this row, between the name and Share), and Save and Share. While a
 * picture is marked up, the markup's own Undo, Redo and Done take the row, as in Photos.
 */
function Breadcrumb({ tab, sheet, onUntuck }: { tab: DocTab; sheet: ReturnType<typeof useOpenSheet>; onUntuck: () => void }) {
  const side = useMobile((s) => s.side)
  const viewer = useViewerState((s) => s[tab.id])
  if (viewer?.markup) return <MarkupRow tab={tab} viewer={viewer} />
  return (
    <div className="m-crumbs">
      <button
        type="button"
        className="m-crumb m-glass"
        aria-label={side ? 'Hide documents' : `Show documents (${tab.title})`}
        onClick={() => {
          // The side tabs come out over the document, not under a panel beside it.
          if (!side) closeSheets(tab)
          setSide(!side)
        }}
      >
        <PanelLeft size={20} className="m-crumb-toggle" />
        <span className="m-crumb-title">{tab.title}</span>
      </button>
      <Pill tab={tab} sheet={sheet} onUntuck={onUntuck} />
      <CrumbEnd tab={tab} />
      <SharePanelSheet tab={tab} />
    </div>
  )
}

/** Marking up a picture: its Undo and Redo at the left and Done at the right, where the name and Share were. */
function MarkupRow({ tab, viewer }: { tab: DocTab; viewer: ViewerState }) {
  return (
    <div className="m-crumbs" data-markup="">
      <div className="m-crumb-group m-glass" role="toolbar" aria-label="Markup">
        <button type="button" aria-label="Undo" disabled={!viewer.canUndo} onClick={() => run(tab.id, 'undo')}>
          <Undo2 size={20} />
        </button>
        <button type="button" aria-label="Redo" disabled={!viewer.canRedo} onClick={() => run(tab.id, 'redo')}>
          <Redo2 size={20} />
        </button>
      </div>
      <button type="button" className="m-done m-glass" onClick={() => run(tab.id, 'markup-done')}>
        Done
      </button>
    </div>
  )
}

/**
 * The breadcrumb's right end, the same in every editor: whether the document is saved, and the
 * system share sheet. Who's editing with you shows here too while a document is shared.
 */
function CrumbEnd({ tab }: { tab: DocTab }) {
  const live = useCollab((s) => s[tab.id]?.status === 'live' || s[tab.id]?.status === 'connecting')
  return (
    <div className="m-crumb-end m-glass">
      {live && <People tab={tab} />}
      <SaveState tab={tab} />
      <button type="button" className="m-share" aria-label="Share" onClick={() => void shareDocument(tab)}>
        <Share size={19} />
      </button>
    </div>
  )
}

/**
 * Saving, at a glance. Writan keeps documents on the phone, so there's no cloud: a document
 * with changes autosave won't keep (a new one, a copy opened from Files, or autosave off) shows
 * Save; one autosave keeps shows a spinner while it saves and a quiet page with a tick once it's
 * saved. Each says it in a quiet grey word, Edited or Saved, never a bare tick: at the top right on
 * iOS that's Done. All of them take the same width, so nothing in the row moves as they change.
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
        <FileWarning size={19} />
      </button>
    )
  }
  // Changes autosave will keep in a moment: the tick, faded until it has.
  if (tab.dirty && covered) {
    return (
      <span className="m-save m-save-word" data-pending="" role="status" aria-label="Changes save in a moment">
        <span className="m-save-label">Edited</span>
      </span>
    )
  }
  if (tab.dirty) {
    return (
      <button type="button" className="m-save m-save-text" onClick={() => void save()}>
        Save
      </button>
    )
  }
  // A clean copy with no file of its own (one read through the browser's picker) has nothing to say.
  if (!tab.path || tab.path.startsWith('browser:')) return null
  return (
    <button
      type="button"
      className="m-save m-save-word"
      aria-label="Saved"
      onClick={() => void showMessage(block ? `${block.message} Changes show Save until you save them.` : 'Changes save on their own a moment after you make them.', 'Saved')}
    >
      <span className="m-save-label">Saved</span>
    </button>
  )
}

/** Live collaboration: Edit together, in the pill's More, and who's in the document while it's shared. */
function People({ tab }: { tab: DocTab }) {
  const state = useCollab((s) => s[tab.id])
  const on = state?.status === 'live' || state?.status === 'connecting'
  const peers = on ? state.peers : []
  return (
    <button type="button" className="m-people" aria-label="Editing together" onClick={(e) => toggleShare(tab, e.currentTarget)}>
      {peers.length ? (
        <span className="m-avatars">
          {peers.slice(0, 3).map((p) => (
            <PeerAvatar key={p.client} peer={p} />
          ))}
        </span>
      ) : (
        <Users size={19} />
      )}
    </button>
  )
}

/** The button that opened editing together: a tap on it again closes the panel rather than counting as one outside it. */
const collabAnchor: { current: HTMLButtonElement | null } = { current: null }

function toggleShare(tab: DocTab, from: HTMLButtonElement) {
  if (useSharePanel.getState().tabId === tab.id) return closeSheets(tab)
  collabAnchor.current = from
  openSheet(tab, 'share')
}

/** Editing together's panel (Share.tsx), as a sheet, while it's open for the document. */
function SharePanelSheet({ tab }: { tab: DocTab }) {
  const openFor = useSharePanel((s) => s.tabId)
  if (openFor !== tab.id) return null
  return (
    <Suspense fallback={null}>
      <SharePanel tabId={tab.id} anchor={collabAnchor} />
    </Suspense>
  )
}

function run(tabId: string, action: string) {
  getEditor(tabId)?.actions?.[action]?.()
}

interface Tool {
  label: string
  icon: ReactNode
  onClick: (e: React.MouseEvent<HTMLButtonElement>) => void
  /** A tool that's on, such as Markdown's source or the tool for an open panel. */
  on?: boolean
  /** Shed into a More menu when a side panel narrows the landscape top bar. */
  secondary?: boolean
  /** Always in the pill's More menu (…): a choice of how the document shows. */
  menu?: boolean
  /** In the menu, the choice that's made: a tick before it. */
  checked?: boolean
  /** In the menu, the group it's in: View (named over it), Find or Share. Groups go in that order. */
  section?: MenuSection
}

/** The pill's More menu, in the same order in every editor: how it shows, tools moved in from a
 *  narrowed pill, finding, then editing together. Only View is named over its items. */
type MenuSection = 'View' | 'Find' | 'Share'
const SECTION_ORDER: (MenuSection | undefined)[] = ['View', undefined, 'Find', 'Share']

/**
 * Something an editor shows on its page, read off an attribute and kept up to date: Markdown's
 * view (read or write) from its class, Word's and PDF's chosen view from data attributes.
 */
function useEditorAttr(tab: DocTab, enabled: boolean, selector: string, attr: string, read: (el: Element) => string | null): string | null {
  const [value, setValue] = useState<string | null>(null)
  useEffect(() => {
    if (!enabled) {
      setValue(null)
      return
    }
    let el: Element | null = null
    const update = () => setValue(el ? read(el) : null)
    const observer = new MutationObserver(update)
    // The editor may still be loading: wait for its page to show.
    const find = () => {
      el = document.querySelector(`.view[data-report-tab="${CSS.escape(tab.id)}"] ${selector}`)
      if (!el) return false
      observer.disconnect()
      observer.observe(el, { attributes: true, attributeFilter: [attr] })
      update()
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
    // `read` is the same for a selector and attribute.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab.id, enabled, selector, attr])
  return value
}

/** Which view a Markdown document shows: its page (read) or its source (write). */
function useMarkdownView(tab: DocTab): string | null {
  return useEditorAttr(tab, tab.kind === 'md', '.md-split', 'class', (el) => el.className.match(/\bmode-(\w+)/)?.[1] ?? null)
}

/** How Word or a PDF is chosen to show on a phone: wrapped to the screen (screen, read) or as its pages (pages, fit). */
function useDocView(tab: DocTab): string | null {
  const docx = tab.kind === 'docx'
  return useEditorAttr(tab, docx || tab.kind === 'pdf', docx ? '.docx-stage' : '.pdf-stage', docx ? 'data-docx-view' : 'data-pdf-choice', (el) =>
    el.getAttribute(docx ? 'data-docx-view' : 'data-pdf-choice'),
  )
}

/**
 * Word's Screen and Page views, and a PDF's Reading and Page views, in the pill's More menu: the
 * same place in both, named, with a tick on the one that shows.
 */
function viewChoices(tab: DocTab, view: string | null): Tool[] {
  if (!view) return []
  const reflowed = tab.kind === 'docx' ? 'screen' : 'read'
  const pick = (want: boolean) => () => {
    if ((view === reflowed) !== want) getEditor(tab.id)?.viewMode?.('cycle')
  }
  return [
    { label: tab.kind === 'docx' ? 'Screen View' : 'Reading View', icon: tab.kind === 'docx' ? <Smartphone size={18} /> : <BookOpenText size={18} />, menu: true, section: 'View', checked: view === reflowed, onClick: pick(true) },
    { label: 'Page View', icon: <FileText size={18} />, menu: true, section: 'View', checked: view !== reflowed, onClick: pick(false) },
  ]
}

/** The document's own tools in the pill, by kind. */
function toolsFor(tab: DocTab, mdView: string | null, docView: string | null, viewer: ViewerState | undefined, sheet: ReturnType<typeof useOpenSheet>, inspectorTab: string | null, landscape: boolean): Tool[] {
  // Word's Comments and PowerPoint's Insert are sheets of their own, with their own buttons.
  const formatOn = sheet === 'right' && !isSoloSection(tab.kind, inspectorTab)
  const format: Tool = { label: 'Format', icon: <span className="m-aa">Aa</span>, on: formatOn, onClick: () => toggleSheet(tab, 'right') }
  const insert: Tool = { label: 'Insert', icon: <Plus size={20} />, on: sheet === 'right' && inspectorTab === 'Insert', secondary: true, onClick: () => toggleSheet(tab, 'right', 'Insert') }
  const outline = (label: string, icon: ReactNode = <ListTree size={19} />): Tool => ({ label, icon, on: sheet === 'left', onClick: () => toggleSheet(tab, 'left') })
  const find: Tool = { label: 'Find', icon: <Search size={19} />, secondary: true, onClick: () => getEditor(tab.id)?.find?.() }
  switch (tab.kind) {
    case 'docx':
      // Insert is a sheet of its own on +, as PowerPoint's is, so Format's tabs are close in height;
      // Find moves into More beside Find and Replace to make room.
      return [format, insert, outline('Outline'), { label: 'Comment', icon: <MessageSquare size={19} />, on: sheet === 'right' && inspectorTab === 'Comments', secondary: true, onClick: () => comment(tab) }, { ...find, menu: true, section: 'Find' }, ...viewChoices(tab, docView)]
    case 'pptx': {
      // Playing the deck matters more on a phone than finding text in it: Play takes Find's place.
      // The filmstrip is how to move between slides (and add one), so there's no Slides tool.
      // Zoom is also on the slide's corner; More's View group has it too, and sideways the speaker
      // notes, since upright they sit under the filmstrip.
      const zoomed = !!document.querySelector('.view[data-active="true"] .deck-stage[data-zoomed]')
      return [
        format,
        insert,
        { label: 'Play', icon: <Play size={19} />, secondary: true, onClick: () => run(tab.id, 'present') },
        { label: zoomed ? 'Fit Slide' : 'Zoom In', icon: zoomed ? <ZoomOut size={18} /> : <ZoomIn size={18} />, menu: true, section: 'View', onClick: () => run(tab.id, 'pptx.edit-zoom') },
        ...(landscape ? [{ label: 'Speaker Notes', icon: <StickyNote size={18} />, menu: true, section: 'View' as const, onClick: () => run(tab.id, 'pptx.notes') }] : []),
        // Find, as in Word's More, beside Find and Replace.
        { ...find, menu: true, section: 'Find' },
      ]
    }
    case 'xlsx':
    case 'csv':
      return [format, outline('Sheets'), find]
    case 'pdf':
      return [{ label: 'Tools', icon: <PenLine size={19} />, on: sheet === 'right', onClick: () => toggleSheet(tab, 'right') }, outline('Pages', <LayoutGrid size={19} />), find, ...viewChoices(tab, docView)]
    case 'md': {
      // Read or edit the source, nothing in between on a phone: the button is on while editing.
      const editing = mdView === 'write'
      const view = (write: boolean) => () => getEditor(tab.id)?.viewMode?.(write ? 'write' : 'read')
      return [
        { label: 'Edit or read', icon: <SquarePen size={19} />, on: editing, onClick: view(!editing) },
        outline('Outline'),
        find,
        // The same two in More's View, named, as Word's and a PDF's are.
        ...(mdView
          ? ([
              { label: 'Reading View', icon: <BookOpenText size={18} />, menu: true, section: 'View', checked: !editing, onClick: view(false) },
              { label: 'Source View', icon: <SquarePen size={18} />, menu: true, section: 'View', checked: editing, onClick: view(true) },
            ] satisfies Tool[])
          : []),
      ]
    }
    case 'image': {
      // A picture is for looking at, as in Photos: Markup brings out its tools (and takes the
      // pill's place, mobile.css), then Actual Size or Fit, and More.
      const tools: Tool[] = []
      if (viewer?.canMarkup) tools.push({ label: 'Markup', icon: <PenTool size={19} />, onClick: () => run(tab.id, 'markup') })
      tools.push(
        viewer?.fitted === false
          ? { label: 'Fit', icon: <Shrink size={19} />, onClick: () => run(tab.id, 'actual-size') }
          : { label: 'Actual Size', icon: <span className="m-one-to-one">1:1</span>, onClick: () => run(tab.id, 'actual-size') },
        { label: 'More', icon: <Ellipsis size={20} />, onClick: () => run(tab.id, 'more') },
      )
      return tools
    }
    default:
      return [find]
  }
}

/** Kinds whose editor replaces in the shared Find bar: Find and Replace is in their More menu. */
const REPLACES = new Set(['docx', 'pptx', 'xlsx', 'csv'])

/**
 * The desktop's floating bar, for a thumb, the same skeleton in every editor: undo and redo, the
 * document's own tools, and More (…) at the end, which holds how the document shows (View), Find
 * and Replace, and Edit Together. Scan is in the side tabs and on Home. A picture's More is its own.
 */
function Pill({ tab, sheet, onUntuck }: { tab: DocTab; sheet: ReturnType<typeof useOpenSheet>; onUntuck: () => void }) {
  const viewer = useViewerState((s) => s[tab.id])
  const inspectorTab = useMobile((s) => s.inspectorTab)
  const landscape = useLandscapePhone()
  const compact = landscape && (sheet === 'left' || sheet === 'right')
  const tools = toolsFor(tab, useMarkdownView(tab), useDocView(tab), viewer, sheet, inspectorTab, landscape)
  // Undo and Redo are muted while there's nothing to undo or redo (an editor's own, or a picture's).
  const history = useHistory((s) => s[tab.id]) ?? (viewer ? { canUndo: viewer.canUndo, canRedo: viewer.canRedo } : undefined)
  // Editing together, for the kinds that can: on while the document is shared or its sheet is open.
  const shareable = useCollab((s) => SHAREABLE.has(tab.kind) || !!s[tab.id])
  const live = useCollab((s) => s[tab.id]?.status === 'live' || s[tab.id]?.status === 'connecting')
  const [moreAt, setMoreAt] = useState<DOMRect | null>(null)
  const moreBtn = useRef<HTMLButtonElement>(null)
  if (REPLACES.has(tab.kind)) tools.push({ label: 'Find and Replace', icon: <Replace size={18} />, menu: true, section: 'Find', onClick: () => getEditor(tab.id)?.replace?.() })
  if (shareable) tools.push({ label: 'Edit Together', icon: <Users size={18} />, on: sheet === 'share' || live, menu: true, section: 'Share', onClick: (e) => toggleShare(tab, e.currentTarget) })
  // Sideways beside a panel the top row is short: secondary tools go into More too, but never the
  // one whose panel is open, which stays in the pill, lit, so the pill says what the panel is for.
  const secondary = tools.filter((t) => t.menu || (compact && t.secondary && !t.on))
  // The pill keeps its width: a lit tool that stayed takes the place of the last of the others
  // (Word's Outline while Insert or Comments is open), which goes into More.
  if (compact && tools.some((t) => t.secondary && t.on)) {
    const spare = tools.filter((t) => !secondary.includes(t) && !t.on && !t.secondary && t !== tools[0]).pop()
    if (spare) secondary.push(spare)
  }
  const collapse = secondary.length > 0
  const shown = tools.filter((t) => !secondary.includes(t))
  useEffect(() => {
    if (!collapse) setMoreAt(null)
  }, [collapse])
  return (
    <div className="m-pill-wrap">
      <div className="m-pill m-glass" role="toolbar" aria-label="Document">
        <button type="button" aria-label="Undo" disabled={history ? !history.canUndo : undefined} onClick={() => run(tab.id, 'undo')}>
          <Undo2 size={19} />
        </button>
        <button type="button" aria-label="Redo" disabled={history ? !history.canRedo : undefined} onClick={() => run(tab.id, 'redo')}>
          <Redo2 size={19} />
        </button>
        {(shown.length > 0 || collapse) && <i className="m-sep" />}
        {shown.map((t) => (
          <button key={t.label} type="button" aria-label={t.label} aria-pressed={t.on ?? undefined} data-on={t.on || undefined} onClick={t.onClick}>
            {t.icon}
          </button>
        ))}
        {collapse && (
          <button
            ref={moreBtn}
            type="button"
            aria-label="More"
            aria-expanded={!!moreAt}
            data-on={!!moreAt || secondary.some((t) => t.on) || undefined}
            onClick={(e) => {
              // Read now: React clears the event's currentTarget before an updater runs. The menu
              // keeps 8 points from the pill itself, not from the button inside it.
              const btn = e.currentTarget.getBoundingClientRect()
              const pill = e.currentTarget.closest('.m-pill')?.getBoundingClientRect() ?? btn
              const at = new DOMRect(btn.left, pill.top, btn.width, pill.height)
              setMoreAt((prev) => (prev ? null : at))
            }}
          >
            <Ellipsis size={20} />
          </button>
        )}
      </div>
      <button type="button" className="m-pill-restore m-glass" aria-label="Show toolbar" onClick={onUntuck}>
        <ChevronUp size={18} />
      </button>
      {moreAt && (
        <RowMenu
          at={moreAt}
          items={SECTION_ORDER.flatMap((group) => secondary.filter((t) => t.section === group)).map((t) => ({
            label: t.label,
            icon: t.icon,
            checked: t.checked,
            section: t.section ?? 'Tools',
            heading: t.section === 'View',
            run: () => t.onClick({ currentTarget: moreBtn.current! } as React.MouseEvent<HTMLButtonElement>),
          }))}
          onClose={() => setMoreAt(null)}
        />
      )}
    </div>
  )
}


/** Puts the side tabs away, then does `f`: what it opens shows on its own. */
const fromSide = (f: () => void) => () => {
  setSide(false)
  f()
}

/** New, Open, Join and Scan, in this order wherever they show: Home's tiles and the side tabs' + menu. */
function createActions() {
  return [
    { label: 'New', icon: <Plus size={22} />, run: () => useNewFile.getState().setOpen(true) },
    // Every tap opens the picker afresh: one iOS never said was closed doesn't hold it up.
    { label: 'Open', icon: <Folder size={21} />, run: () => void useWorkspace.getState().openDialog() },
    { label: 'Join', icon: <Users size={21} />, run: () => showJoinDialog() },
    { label: 'Scan', icon: <ScanLine size={21} />, run: openCamera },
  ]
}

/** When a document was last opened, as Files says it: Just now, 5 min ago, Today, Yesterday, Monday, 12 Nov. */
export function openedWhen(at: number, now = Date.now()): string {
  const ago = now - at
  if (ago < 60_000) return 'Just now'
  if (ago < 3_600_000) return `${Math.floor(ago / 60_000)} min ago`
  const day = new Date(now)
  day.setHours(0, 0, 0, 0)
  const start = day.getTime()
  if (at >= start) return 'Today'
  if (at >= start - 86_400_000) return 'Yesterday'
  const date = new Date(at)
  if (at >= start - 6 * 86_400_000) return date.toLocaleDateString(undefined, { weekday: 'long' })
  const year = date.getFullYear() === day.getFullYear() ? undefined : 'numeric'
  return date.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year })
}

/** A content URI's last part is percent-encoded and may carry the provider's prefix. */
function prettyName(path: string) {
  let last = basename(path)
  try {
    last = decodeURIComponent(last)
  } catch {
    // Not encoded after all.
  }
  return last.replace(/^.*[:/]/, '')
}

/** A recent file's name, without the extension its badge already shows. */
const recentTitle = (path: string) => prettyName(path).replace(/\.[^.]+$/, '') || prettyName(path)

/** The file name a document is sent under: its own, or its title with its kind's extension. */
function fileNameFor(tab: DocTab): string {
  const own = tab.path && !tab.path.startsWith('browser:') ? prettyName(tab.path) : ''
  if (own && /\.[a-z0-9]+$/i.test(own)) return own
  return `${tab.title}.${KINDS[tab.kind]?.extensions[0] ?? 'txt'}`
}

/** What a file is, for a share sheet that wants to know. */
function mimeFor(name: string): string {
  const ext = name.split('.').pop()?.toLowerCase() ?? ''
  const types: Record<string, string> = {
    docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    xlsx: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    pptx: 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
    pdf: 'application/pdf',
    md: 'text/markdown',
    txt: 'text/plain',
    csv: 'text/csv',
    jpg: 'image/jpeg',
    jpeg: 'image/jpeg',
    png: 'image/png',
    heic: 'image/heic',
    gif: 'image/gif',
    webp: 'image/webp',
  }
  return types[ext] ?? 'application/octet-stream'
}

/**
 * The system share sheet (AirDrop, Messages, Mail, Save to Files, Print) for the document as it
 * is now, unsaved changes and all. The browser preview has no share sheet and does nothing.
 */
export async function shareDocument(tab: DocTab) {
  release()
  try {
    const editor = getEditor(tab.id)
    editor?.prepareSave?.()
    const bytes = (await editor?.getBytes()) ?? tab.bytes
    if (!bytes) return
    const name = fileNameFor(tab)
    if (hasNative()) {
      await shareFile(name, bytes)
      return
    }
    const file = new File([bytes as BlobPart], name, { type: mimeFor(name) })
    if (navigator.canShare?.({ files: [file] })) await navigator.share({ files: [file], title: tab.title })
  } catch {
    // Dismissed, or no share sheet here (the browser preview).
  }
}

/** The one row of the side tabs that's swiped open, so opening another closes it. */
let swiped: (() => void) | null = null

/**
 * A row of the side tabs or Recent: a document's badge, name and where it is. In the side tabs it
 * ends in a button you can see, as Files' rows do: Close (an x in a grey circle) on an open
 * document, More (…) on a recent one. Swiping it left shows its action (Close, Remove) too, and a
 * long way left does it; pressing and holding opens the menu. The document in front has its name
 * in the accent colour and a heavier weight, not a fill.
 */
function DocRow({
  kind,
  title,
  sub,
  live,
  edited,
  current,
  onOpen,
  action,
  menu,
  end,
}: {
  kind: DocKind
  title: string
  sub: ReactNode
  live?: boolean
  /** Changes not saved yet: a dot before where it is. */
  edited?: boolean
  current?: boolean
  onOpen: () => void
  action: { label: string; run: () => void }
  menu: MenuItem[]
  /** A button at the row's end: Close (an open document) or More (a recent one's menu). */
  end?: 'close' | 'more'
}) {
  const row = useRef<HTMLDivElement>(null)
  const front = useRef<HTMLDivElement>(null)
  const [menuAt, setMenuAt] = useState<DOMRect | null>(null)
  /** How far the row is swiped open, in points (negative: to the left). */
  const offset = useRef(0)
  const ACTION = 88
  // The latest action, for the listeners, which stay put across renders (a hold's timer with them).
  const actionRef = useRef(action)
  actionRef.current = action

  const place = (x: number, animate: boolean) => {
    offset.current = x
    const el = front.current
    if (!el) return
    el.style.transition = animate ? 'transform 0.28s cubic-bezier(0.2, 0.8, 0.2, 1)' : 'none'
    el.style.transform = x ? `translateX(${x}px)` : ''
    row.current?.toggleAttribute('data-swiped', x !== 0)
  }

  useEffect(() => {
    const el = row.current
    if (!el) return
    let start: { x: number; y: number; base: number } | null = null
    let dragging = false
    let hold = 0
    /** The menu came up: lifting the finger mustn't also tap what's under it. */
    let held = false
    const width = () => el.getBoundingClientRect().width
    const down = (e: TouchEvent) => {
      if (e.touches.length !== 1) return
      const t = e.touches[0]
      start = { x: t.clientX, y: t.clientY, base: offset.current }
      dragging = false
      held = false
      if (swiped && offset.current === 0) swiped()
      // Pressing and holding, still: the menu.
      clearTimeout(hold)
      hold = window.setTimeout(() => {
        if (!start || dragging) return
        start = null
        held = true
        navigator.vibrate?.(8)
        setMenuAt(el.getBoundingClientRect())
      }, 480)
    }
    const move = (e: TouchEvent) => {
      if (!start) return
      const t = e.touches[0]
      const dx = t.clientX - start.x
      const dy = t.clientY - start.y
      if (!dragging) {
        if (Math.abs(dx) < 8 && Math.abs(dy) < 8) return
        clearTimeout(hold)
        // Scrolling, or a swipe right on a closed row: not ours.
        if (Math.abs(dy) > Math.abs(dx) || (start.base === 0 && dx > 0)) {
          start = null
          return
        }
        dragging = true
      }
      e.preventDefault()
      e.stopPropagation()
      let x = Math.min(0, start.base + dx)
      // Past the action it follows the finger more slowly, as iOS's rows do.
      if (x < -ACTION) x = -ACTION + (x + ACTION) * 0.85
      place(Math.max(-width(), x), false)
    }
    const up = (e: TouchEvent) => {
      clearTimeout(hold)
      if (held && e.type === 'touchend') e.preventDefault()
      held = false
      const was = dragging
      start = null
      dragging = false
      if (!was) return
      e.stopPropagation()
      const x = offset.current
      if (x < -width() * 0.6) {
        place(-width(), true)
        window.setTimeout(() => {
          place(0, false)
          actionRef.current.run()
        }, 200)
      } else if (x < -ACTION / 2) {
        place(-ACTION, true)
        swiped = () => {
          place(0, true)
          swiped = null
        }
      } else place(0, true)
    }
    el.addEventListener('touchstart', down, { passive: true })
    el.addEventListener('touchmove', move, { passive: false })
    el.addEventListener('touchend', up)
    el.addEventListener('touchcancel', up)
    return () => {
      clearTimeout(hold)
      el.removeEventListener('touchstart', down)
      el.removeEventListener('touchmove', move)
      el.removeEventListener('touchend', up)
      el.removeEventListener('touchcancel', up)
    }
  }, [])

  /** A tap on a row that's swiped open closes it rather than doing anything else. */
  const settle = () => {
    if (!offset.current) return false
    place(0, true)
    swiped = null
    return true
  }
  return (
    <div ref={row} className="m-doc" data-swipe-row="" data-current={current || undefined} data-menu={menuAt ? '' : undefined}>
      <button
        type="button"
        className="m-doc-action"
        aria-label={`${action.label} ${title}`}
        tabIndex={-1}
        onClick={() => {
          place(0, false)
          swiped = null
          action.run()
        }}
      >
        {action.label}
      </button>
      <div ref={front} className="m-doc-front">
        <button
          type="button"
          className="m-doc-main"
          aria-current={current || undefined}
          onClick={() => settle() || onOpen()}
          onContextMenu={(e) => {
            e.preventDefault()
            setMenuAt(row.current?.getBoundingClientRect() ?? null)
          }}
        >
          <DocBadge kind={kind} size={30} />
          <span className="m-doc-text">
            <span className="m-doc-name">{title}</span>
            <span className="m-doc-sub">
              {live ? <i className="m-live" /> : edited ? <i className="m-edited" aria-label="Not saved" /> : null}
              <span className="m-doc-where">{sub}</span>
            </span>
          </span>
        </button>
        {end && (
          <button
            type="button"
            className="m-doc-end"
            data-end={end}
            aria-label={end === 'close' ? `Close ${title}` : `More for ${title}`}
            onClick={() => {
              if (settle()) return
              if (end === 'close') action.run()
              else setMenuAt(row.current?.getBoundingClientRect() ?? null)
            }}
          >
            <span aria-hidden="true">{end === 'close' ? <X size={18} strokeWidth={2} /> : <Ellipsis size={20} />}</span>
          </button>
        )}
      </div>
      {menuAt && <RowMenu at={menuAt} items={menu} onClose={() => setMenuAt(null)} />}
    </div>
  )
}

interface MenuItem {
  label: string
  icon: ReactNode
  run: () => void
  destructive?: boolean
  /** One of a choice (Word's Screen and Page views): a tick before the one that's made. */
  checked?: boolean
  /** The group it's in; a separator band parts groups, as in iOS's menus. */
  section?: string
  /** Its group's name shows over the group's first item. */
  heading?: boolean
}

/** The safe area's insets (status bar, notch or island, home indicator), read off the shell's own variables. */
function safeInsets() {
  const probe = document.createElement('div')
  probe.style.cssText = 'position:fixed;visibility:hidden;pointer-events:none;top:var(--m-top,0px);bottom:var(--m-home-inset,0px);left:var(--m-safe-left,0px);right:var(--m-safe-right,0px)'
  document.documentElement.append(probe)
  const cs = getComputedStyle(probe)
  const px = (v: string) => parseFloat(v) || 0
  const insets = { top: px(cs.top), bottom: px(cs.bottom), left: px(cs.left), right: px(cs.right) }
  probe.remove()
  return insets
}

/**
 * A menu from a button or a long press: under it, or over it when there's more room there, as iOS
 * places one. It lines up with the end of what opened it (a row, the pill's More), or with its
 * start (`align`: the side tabs' +). It's measured once it's drawn and always stays inside the safe
 * screen, 8 points from its edges and 8 from what opened it (and inside `within`, the side tabs'
 * list, when given): when neither side has room for all of it, it takes the larger one and scrolls.
 */
function RowMenu({ at, items, onClose, align = 'end', within }: { at: DOMRect; items: MenuItem[]; onClose: () => void; align?: 'start' | 'end'; within?: DOMRect | null }) {
  const box = useRef<HTMLDivElement>(null)
  const [place, setPlace] = useState<{ top: number; maxHeight?: number; below: boolean } | null>(null)
  const GAP = 8
  const WIDTH = 250
  const safe = useState(safeInsets)[0]
  const minX = Math.max(GAP + safe.left, within ? within.left + GAP : 0)
  const maxX = Math.min(innerWidth - GAP - safe.right, within ? within.right - GAP : innerWidth)
  const width = Math.min(WIDTH, maxX - minX)
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    const tall = el.scrollHeight
    const top0 = Math.max(GAP, safe.top + 4)
    const bottom0 = innerHeight - Math.max(GAP, safe.bottom + 4)
    const roomBelow = bottom0 - (at.bottom + GAP)
    const roomAbove = at.top - GAP - top0
    // Under its trigger when it fits there; over it when it fits there; else the roomier side, scrolling.
    const below = roomBelow >= tall || (roomAbove < tall && roomBelow >= roomAbove)
    const room = below ? roomBelow : roomAbove
    const h = Math.min(tall, room)
    // When even the roomier side is short, it ends at the screen's safe edge and scrolls, and what
    // opened it stays in sight.
    const top = below ? at.bottom + GAP : Math.max(top0, at.top - GAP - h)
    setPlace({ top, below, maxHeight: tall > room ? bottom0 - top : undefined })
  }, [at, safe, items.length])
  const style: React.CSSProperties = { maxWidth: width, top: place?.top ?? 0, visibility: place ? undefined : 'hidden' }
  if (place?.maxHeight) Object.assign(style, { maxHeight: place.maxHeight, overflowY: 'auto', overscrollBehavior: 'contain' })
  if (align === 'start') style.left = Math.max(minX, Math.min(maxX - width, at.left))
  else style.right = innerWidth - Math.max(minX + width, Math.min(maxX, at.right))
  const below = place?.below ?? true
  const ticks = items.some((i) => i.checked !== undefined)
  return createPortal(
    <div className="m-menu-layer" onClick={onClose} onContextMenu={(e) => e.preventDefault()}>
      <div ref={box} className="m-menu" role="menu" style={style} data-below={below || undefined} data-align={align} data-ticks={ticks || undefined} onClick={(e) => e.stopPropagation()}>
        {items.map((item, i) => {
          const starts = i === 0 || item.section !== items[i - 1].section
          return (
            <Fragment key={item.label}>
              {starts && i > 0 && <i className="m-menu-gap" role="separator" />}
              {starts && item.heading && <div className="m-menu-head">{item.section}</div>}
              <button
                type="button"
                role={item.checked !== undefined ? 'menuitemradio' : 'menuitem'}
                aria-checked={item.checked}
                data-destructive={item.destructive || undefined}
                onClick={() => {
                  onClose()
                  item.run()
                }}
              >
                {ticks && <span className="m-menu-tick">{item.checked && <Check size={17} strokeWidth={2.4} />}</span>}
                <span className="m-menu-label">{item.label}</span>
                {item.icon}
              </button>
            </Fragment>
          )
        })}
      </div>
    </div>,
    document.body,
  )
}

function TabRow({ tab, active, showFolder = true }: { tab: DocTab; active: boolean; showFolder?: boolean }) {
  const live = useCollab((s) => s[tab.id]?.status === 'live')
  const guest = useCollab((s) => s[tab.id]?.role === 'guest')
  const opened = useWorkspace((s) => (tab.path ? s.recents.find((r) => r.path === tab.path)?.openedAt : undefined))
  // A shared document says so, so two Untitled ones can be told apart.
  const state = live ? (guest ? 'Shared with you' : 'Shared') : tab.dirty ? 'Edited' : opened ? openedWhen(opened) : !tab.path ? 'Not saved yet' : null
  const where = (showFolder ? folderOf(tab.path) : null) ?? (live || !tab.path || state ? null : KINDS[tab.kind]?.label)
  const close = () => void useWorkspace.getState().closeTab(tab.id)
  return (
    <DocRow
      kind={tab.kind}
      title={tab.title}
      sub={[state, where].filter(Boolean).join(' · ')}
      live={live}
      edited={tab.dirty}
      current={active}
      onOpen={() => (active ? setSide(false) : useWorkspace.getState().activate(tab.id))}
      action={{ label: 'Close', run: close }}
      end="close"
      menu={[
        { label: 'Share', icon: <Share size={18} />, run: fromSide(() => void shareDocument(tab)) },
        { label: 'Close', icon: <X size={18} />, run: close, destructive: true },
      ]}
    />
  )
}

function RecentRow({ recent, more, showFolder = true }: { recent: RecentFile; more?: boolean; showFolder?: boolean }) {
  const remove = () => useWorkspace.getState().removeRecent(recent.path)
  const open = () => void useWorkspace.getState().openPaths([recent.path])
  return (
    <DocRow
      kind={recent.kind}
      title={recentTitle(recent.path)}
      sub={[openedWhen(recent.openedAt), showFolder && folderOf(recent.path)].filter(Boolean).join(' · ')}
      onOpen={open}
      action={{ label: 'Remove', run: remove }}
      end={more ? 'more' : undefined}
      menu={[
        { label: 'Open', icon: <FolderOpen size={18} />, run: open },
        { label: 'Remove from Recent', icon: <X size={18} />, run: remove, destructive: true },
      ]}
    />
  )
}

/** A search field, as the top of Files' and Notes' lists has. */
function SearchField({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  return (
    <label className="m-search">
      <Search size={17} aria-hidden="true" />
      <input type="search" value={value} placeholder="Search" aria-label="Search documents" enterKeyHint="search" autoComplete="off" spellCheck={false} onChange={(e) => onChange(e.target.value)} />
      {value && (
        <button type="button" className="m-search-clear" aria-label="Clear" onClick={() => onChange('')}>
          <CircleX size={17} />
        </button>
      )}
    </label>
  )
}

const matches = (query: string, name: string) => !query.trim() || name.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase())

/**
 * The document switcher, one design upright and sideways: a title row (Writan's mark and Documents,
 * then + and Done), search, the files (what's open, then what was), and a 44-point toolbar pinned
 * above the home indicator with Settings and Open, as Notes keeps its folder list's tools at the
 * bottom. + is for making one (New, Join, Scan); Open says what it does in the bar. Done, a tap on
 * the dimmed document or a swipe back returns to the document. At rest the list ends on a whole
 * row above the bar, never through one; scrolled, rows pass under the bar.
 */
function SideTabs({ open }: { open: boolean }) {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const recents = useWorkspace((s) => s.recents)
  const [query, setQuery] = useState('')
  const [addAt, setAddAt] = useState<DOMRect | null>(null)
  const [under, setUnder] = useState(false)
  const [allRecent, setAllRecent] = useState(false)
  const light = useLightTheme()
  const scroll = useRef<HTMLDivElement>(null)
  const panel = useRef<HTMLElement>(null)
  // The toolbar draws its edge only while rows run on under it, as iOS's bars do.
  const measure = () => {
    const el = scroll.current
    if (el) setUnder(el.scrollTop + el.clientHeight < el.scrollHeight - 1)
  }
  // At rest the list ends on a row's edge: where the room runs out partway through a row (or a
  // list's heading), the list stops above it, so no row shows sliced by the bar. The rest scrolls.
  const fit = () => {
    const el = scroll.current
    if (!el) return
    el.style.removeProperty('max-height')
    const room = el.clientHeight
    if (el.scrollHeight <= room + 1) return measure()
    const top = el.getBoundingClientRect().top - el.scrollTop
    // Rows and headings, in either column (sideways the lists sit side by side): the list may end
    // at the foot of one, or in the room between, never through one.
    const parts = [...el.querySelectorAll<HTMLElement>('.m-doc, .m-section-head, .m-quiet, .m-side-more')].map((part) => {
      const box = part.getBoundingClientRect()
      return { top: box.top - top, bottom: box.bottom - top, head: part.classList.contains('m-section-head') }
    })
    const cuts = (y: number) => parts.some((p) => p.top < y - 0.5 && p.bottom > y + 0.5)
    let end = [room, ...parts.map((p) => p.bottom)].filter((y) => y <= room && !cuts(y)).reduce((a, b) => Math.max(a, b), 0)
    // A list's heading alone at the end says nothing: end above it too.
    const head = parts.find((p) => p.head && Math.abs(p.bottom - end) < 1)
    if (head) end = head.top - 6
    if (end > 0) el.style.maxHeight = `${Math.ceil(end)}px`
    measure()
  }
  useEffect(() => {
    const el = scroll.current
    if (!el) return
    fit()
    const resize = new ResizeObserver(fit)
    resize.observe(panel.current ?? el)
    if (el.firstElementChild) resize.observe(el.firstElementChild)
    return () => resize.disconnect()
  }, [])
  // Each time it comes out it starts at the top, unsearched.
  useEffect(() => {
    if (open) return
    swiped?.()
    setQuery('')
    setAddAt(null)
    setAllRecent(false)
    scroll.current?.scrollTo({ top: 0 })
  }, [open])
  const openPaths = new Set(tabs.map((t) => t.path))
  const shown = tabs.filter((t) => matches(query, t.title))
  const found = recents.filter((r) => !openPaths.has(r.path) && matches(query, prettyName(r.path)))
  // Ten, then Show All, as Files' Recents does: the list fills the drawer without running on.
  const cut = !allRecent && !query.trim() && found.length > RECENT_SHOWN + 1
  const recent = cut ? found.slice(0, RECENT_SHOWN) : found
  const settings = fromSide(() => useSettings.getState().setOpen(true))
  // Where a file is helps only to tell files apart: when they're all in one folder it says nothing.
  const folders = new Set([...shown.map((t) => folderOf(t.path)), ...recent.map((r) => folderOf(r.path))].filter(Boolean))
  const showFolder = folders.size > 1
  const actions = createActions()
  const openFile = fromSide(actions.find((a) => a.label === 'Open')!.run)
  // + makes a document; Open has its own place in the toolbar.
  const adds: MenuItem[] = actions.filter((a) => a.label !== 'Open').map((a) => ({
    label: MENU_LABELS[a.label] ?? a.label,
    icon: a.icon,
    // Scan puts the side tabs away itself, as the camera comes up.
    run: a.label === 'Scan' ? a.run : fromSide(a.run),
  }))
  return (
    <aside ref={panel} className="m-side" data-open={open || undefined} aria-label="Documents" inert={!open}>
      <div className="m-side-head">
        <div className="m-side-nav">
          <h2 className="m-side-title">
            <Logo size={28} variant={light ? 'light' : 'dark'} />
            <span>Documents</span>
          </h2>
          <button
            type="button"
            className="m-nav-btn m-side-add"
            aria-label="Add a document"
            aria-haspopup="menu"
            aria-expanded={!!addAt}
            onClick={(e) => {
              const at = e.currentTarget.getBoundingClientRect()
              setAddAt((prev) => (prev ? null : at))
            }}
          >
            <Plus size={25} strokeWidth={2.1} />
          </button>
          <button type="button" className="m-side-done" onClick={() => setSide(false)}>
            Done
          </button>
        </div>
        <SearchField value={query} onChange={setQuery} />
      </div>
      <div
        ref={scroll}
        className="m-side-scroll"
        onScroll={(e) => {
          // Scrolled, the list runs on to the bar and under its edge; back at the top it ends on a row again.
          if (e.currentTarget.scrollTop > 0) e.currentTarget.style.removeProperty('max-height')
          else fit()
          measure()
        }}
      >
        <div className="m-side-lists">
        {shown.length > 0 && (
          <section className="m-section" aria-label="Open now">
            <h3 className="m-section-head">Open now</h3>
            <div className="m-group">
              {shown.map((t) => (
                <TabRow key={t.id} tab={t} active={t.id === activeId} showFolder={showFolder} />
              ))}
            </div>
          </section>
        )}
        <section className="m-section" aria-label="Recent">
          <h3 className="m-section-head">Recent</h3>
          {recent.length > 0 && (
            <div className="m-group">
              {recent.map((r) => (
                <RecentRow key={r.path} recent={r} more showFolder={showFolder} />
              ))}
              {cut && (
                <button type="button" className="m-side-more" onClick={() => setAllRecent(true)}>
                  <span>Show All</span>
                  <span className="m-side-more-count">{found.length}</span>
                </button>
              )}
            </div>
          )}
          {!recent.length && (
            <p className="m-quiet">{query.trim() ? `Nothing called “${query.trim()}”.` : 'Documents you close stay here, so you can open them again.'}</p>
          )}
        </section>
        </div>
      </div>
      <div className="m-side-bar" data-under={under || undefined}>
        <button type="button" className="m-side-tool" onClick={settings}>
          <Settings size={21} />
          <span>Settings</span>
        </button>
        <button type="button" className="m-side-tool" onClick={openFile}>
          <FolderOpen size={21} />
          <span>Open</span>
        </button>
      </div>
      {addAt && <RowMenu at={addAt} items={adds} within={sideList(panel.current)} onClose={() => setAddAt(null)} />}
    </aside>
  )
}

/** The side tabs' list, between its 16-point insets: where its + menu keeps to. */
function sideList(panel: HTMLElement | null) {
  const list = panel?.querySelector('.m-group, .m-search')?.getBoundingClientRect()
  const box = panel?.getBoundingClientRect()
  if (!list || !box) return null
  return new DOMRect(list.left - 8, box.top, list.width + 16, box.height)
}

/** How many recent documents the side tabs list before Show All. */
const RECENT_SHOWN = 10

/** In the side tabs' + menu each says what it does in full, as a menu's items do. */
const MENU_LABELS: Record<string, string> = {
  New: 'New Document',
  Open: 'Open from Files',
  Join: 'Join a Document',
  Scan: 'Scan Document',
}

/**
 * New, Open, Join and Scan, as filled buttons with their names, on Home (the side tabs have the
 * same four, in the same order, under their +). Filled, so they read as things to do, not as a tab bar.
 */
function CreateButtons({ className, onRun }: { className: string; onRun: (a: ReturnType<typeof createActions>[number]) => void }) {
  return (
    <nav className={`m-actions ${className}`} aria-label="Add a document">
      {createActions().map((a) => (
        <button key={a.label} type="button" className="m-action" onClick={() => onRun(a)}>
          {a.icon}
          <span>{a.label}</span>
        </button>
      ))}
    </nav>
  )
}

/** Nothing open: New, Open, Join and Scan, then recent files. Sideways, the actions and the list sit side by side. */
function MobileStart() {
  const recents = useWorkspace((s) => s.recents)
  const [query, setQuery] = useState('')
  const light = useLightTheme()
  const shown = recents.filter((r) => matches(query, prettyName(r.path))).slice(0, 30)
  return (
    <div className="m-start" data-empty={recents.length ? undefined : ''}>
      <div className="m-start-scroll">
        <div className="m-start-head">
          <Logo size={34} variant={light ? 'light' : 'dark'} />
          <h1 className="m-large-title">Writan</h1>
          <button type="button" className="m-nav-btn" aria-label="Settings" onClick={() => useSettings.getState().setOpen(true)}>
            <Settings size={22} />
          </button>
        </div>
        <CreateButtons className="m-start-actions" onRun={(a) => void a.run()} />
        {recents.length ? (
          <section className="m-section m-start-recent" aria-label="Recent">
            <h3 className="m-section-head">Recent</h3>
            {recents.length > 6 && <SearchField value={query} onChange={setQuery} />}
            {shown.length > 0 && (
              <div className="m-group">
                {shown.map((r) => (
                  <RecentRow key={r.path} recent={r} />
                ))}
              </div>
            )}
            {!shown.length && <p className="m-quiet">Nothing called “{query.trim()}”.</p>}
          </section>
        ) : (
          <section className="m-section m-start-recent m-start-empty" aria-label="Recent">
            <h3 className="m-section-head">Recent</h3>
            <div className="m-group m-empty">
              <span className="m-empty-icon" aria-hidden="true">
                <Files size={28} strokeWidth={1.5} />
              </span>
              <h2>No recent documents</h2>
              <p>Word, Excel, PowerPoint and PDF files you open, create or scan show up here.</p>
              <button type="button" className="m-empty-action" onClick={() => void useWorkspace.getState().openDialog()}>
                <FolderOpen size={18} />
                Open from Files
              </button>
            </div>
          </section>
        )}
      </div>
    </div>
  )
}
