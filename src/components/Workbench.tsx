import { Heading } from '../mobile/Controls'
import { ChevronLeft, X, Search, ChevronUp, ChevronDown, ChevronRight, Contrast, Minus, Plus, Redo2, Undo2 } from 'lucide-react'
import type { ReactNode } from 'react'
import { createContext, lazy, Suspense, useContext, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { create } from 'zustand'
import type { DocKind } from '../lib/kinds'
import type { DocTab } from '../state/workspace'
import { useWorkspace } from '../state/workspace'
import { useAppearance } from '../state/appearance'
import { withKeys } from '../state/shortcuts'
import { shortcut } from '../lib/platform'
import { fitPanels, useTileFit } from '../state/tileFit'
import { AgentsPanel, useAgentsShown } from './AgentChat'
import { usePartHistoryShown } from '../state/partHistory'
import { Button, IconButton, KindIcon } from './ui'
import { useWide } from '../mobile/wide'

// A part's history loads the first time one opens.
const PartHistory = lazy(() => import('./PartHistory'))

const WIDTH_KEY = 'workspace.sidebarWidths'
const savedWidths = (() => {
  try {
    return JSON.parse(localStorage.getItem(WIDTH_KEY) || '{}') as { left?: number; right?: number; explorer?: number }
  } catch {
    return {}
  }
})()
if (savedWidths.left) document.documentElement.style.setProperty('--left-w', `${savedWidths.left}px`)
if (savedWidths.right) document.documentElement.style.setProperty('--right-w', `${savedWidths.right}px`)
if (savedWidths.explorer) document.documentElement.style.setProperty('--explorer-w', `${savedWidths.explorer}px`)

/** The drag handle on a sidebar's inner edge. `explorer` is the open folder's sidebar, at the far left. */
export function Resizer({ side }: { side: 'left' | 'right' | 'explorer' }) {
  const [dragging, setDragging] = useState(false)
  return (
    <div
      className={`sidebar-resizer ${dragging ? 'dragging' : ''}`}
      onPointerDown={(e) => {
        e.preventDefault()
        const el = e.currentTarget
        el.setPointerCapture(e.pointerId)
        setDragging(true)
        const startX = e.clientX
        const startW = (el.parentElement as HTMLElement).getBoundingClientRect().width
        let pendingX = startX
        let raf = 0
        const apply = () => {
          raf = 0
          const delta = side === 'right' ? startX - pendingX : pendingX - startX
          const w = Math.round(Math.min(440, Math.max(200, startW + delta)))
          document.documentElement.style.setProperty(`--${side}-w`, `${w}px`)
        }
        const onMove = (ev: PointerEvent) => {
          pendingX = ev.clientX
          if (!raf) raf = requestAnimationFrame(apply)
        }
        const onUp = () => {
          if (raf) {
            cancelAnimationFrame(raf)
            apply()
          }
          setDragging(false)
          el.removeEventListener('pointermove', onMove)
          el.removeEventListener('pointerup', onUp)
          el.removeEventListener('pointercancel', onUp)
          const w = parseInt(getComputedStyle(document.documentElement).getPropertyValue(`--${side}-w`))
          if (!Number.isNaN(w)) {
            localStorage.setItem(WIDTH_KEY, JSON.stringify({ ...savedWidths, [side]: w }))
            savedWidths[side] = w
          }
        }
        el.addEventListener('pointermove', onMove)
        el.addEventListener('pointerup', onUp)
        el.addEventListener('pointercancel', onUp)
      }}
      onDoubleClick={() => {
        document.documentElement.style.removeProperty(`--${side}-w`)
        delete savedWidths[side]
        localStorage.setItem(WIDTH_KEY, JSON.stringify(savedWidths))
      }}
    />
  )
}

/** Which side panels each open tab's editor has, and which are open: the title bar's toggles follow the tab in front. */
export const usePanels = create<Record<string, { left: boolean; right: boolean; leftOpen: boolean; rightOpen: boolean; docked?: boolean }>>(() => ({}))

/** The docked footer row's right end, where an editor's CanvasBar goes. Undefined outside a Workbench. */
const FootContext = createContext<HTMLElement | null | undefined>(undefined)

/**
 * The document's controls (page or slide position, zoom, undo): docked in the footer row under
 * the document. Outside a Workbench (a plugin's editor on its own) they float at the bottom.
 */
export function CanvasBar({ children }: { children: ReactNode }) {
  const foot = useContext(FootContext)
  if (foot === undefined) return <div className="canvas-bar floating">{children}</div>
  if (!foot) return null
  return createPortal(<div className="canvas-bar">{children}</div>, foot)
}

/**
 * Three-pane layout shared by every editor: a navigation sidebar on the left, the document in
 * the middle with its footer row, and an inspector on the right. The side panels are columns of
 * soft blocks (Section); which are open is remembered per document type, and their toggles are in
 * the title bar.
 */
export function Workbench({
  tab,
  left,
  leftFooter,
  mobileTitle,
  right,
  dock,
  children,
}: {
  tab: DocTab
  left?: ReactNode
  /** Counts for the footer row: pages, words, sheets. */
  leftFooter?: ReactNode
  mobileTitle?: string
  right?: ReactNode
  /** On a phone or tablet, the inspector is a column beside the document in a wide window instead of a sheet over it. */
  dock?: boolean
  children: ReactNode
}) {
  // In split view the panels start hidden, to leave room for both documents.
  const split = useWorkspace((s) => (s.split?.includes(tab.id) ? (s.splitPanels[tab.id] ?? NO_PANELS) : null))
  const leftShown = useWorkspace((s) => s.leftOpen[tab.kind])
  const rightShown = useWorkspace((s) => s.rightOpen[tab.kind])
  // The agents in a shared document and their chat take the inspector's place while they're shown.
  const agents = useAgentsShown(tab.id)
  // So does the history of a paragraph, slide or range the person asked for.
  const history = usePartHistoryShown(tab.id)
  const wantLeft = left != null && (split ? split.left : leftShown)
  const wantRight = history || agents || (right != null && (split ? split.right : rightShown))
  // In a narrow window, a panel gives way to the document (state/tileFit.ts). The room is the
  // workbench's own width, which leaves out an open folder's sidebar. A split view's panes follow
  // their own settings.
  const [room, setRoom] = useState(0)
  const [bench, setBench] = useState<HTMLDivElement | null>(null)
  useEffect(() => {
    if (!bench || split) return
    const seen = new ResizeObserver(([entry]) => setRoom(Math.round(entry.contentRect.width)))
    seen.observe(bench)
    return () => seen.disconnect()
  }, [bench, split])
  const asked = useTileFit((s) => s.asked)
  const askedHere = useTileFit((s) => s.width >= s.askedWidth)
  const fit = room && !split ? fitPanels({ left: wantLeft, right: wantRight }, room, panelWidth('left'), panelWidth('right'), asked, askedHere) : null
  const leftOpen = fit ? fit.left : wantLeft
  const rightOpen = fit ? fit.right : wantRight
  const hiddenLeft = wantLeft && !leftOpen
  const hiddenRight = wantRight && !rightOpen
  const mobile = import.meta.env.VITE_MOBILE === '1'
  const leftTitle = tab.kind === 'pptx' ? 'Slides' : tab.kind === 'xlsx' ? 'Sheets' : 'Outline'
  const rightTitle = mobileTitle ?? (tab.kind === 'pptx' ? 'Design' : 'Format')
  const [foot, setFoot] = useState<HTMLElement | null>(null)
  const wide = useWide()
  const docked = mobile && wide && !!dock && rightOpen

  useEffect(() => {
    usePanels.setState({ [tab.id]: { left: left != null, right: right != null, leftOpen, rightOpen, docked } })
  }, [tab.id, left != null, right != null, leftOpen, rightOpen, docked]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    useTileFit.setState((s) => ({ hidden: { ...s.hidden, [tab.id]: { left: hiddenLeft, right: hiddenRight } } }))
    return () =>
      useTileFit.setState((s) => {
        const { [tab.id]: _gone, ...rest } = s.hidden
        return { hidden: rest }
      })
  }, [tab.id, hiddenLeft, hiddenRight])
  useEffect(
    () => () =>
      usePanels.setState((s) => {
        const { [tab.id]: _gone, ...rest } = s
        return rest
      }, true),
    [tab.id],
  )

  return (
    <div className="workbench" ref={mobile ? undefined : setBench} data-kind={mobile ? tab.kind : undefined}>
      {leftOpen && (
        <aside className="pane left" aria-label="Sidebar">
          {mobile && <Heading title={leftTitle} close={()=>useWorkspace.getState().toggleLeft()} />}
          <div className="sidebar-scroll" onClick={mobile ? e=>{if ((e.target as Element).closest('.outline-item') && !(e.target as Element).closest('.outline-twisty')) useWorkspace.getState().toggleLeft()} : undefined}>
            {mobile && tab.kind!=='pdf' && leftFooter && <div className="m-count">{leftFooter}</div>}
            {left}
          </div>
          <Resizer side="left" />
        </aside>
      )}
      <main className="canvas">
        {split && <SplitHead tab={tab} />}
        <div className="canvas-body">
          <FootContext.Provider value={foot}>{children}</FootContext.Provider>
        </div>
        <footer className="panel-foot">
          {leftFooter && <div className="panel-foot-status">{leftFooter}</div>}
          <div className="panel-foot-end" ref={setFoot} />
        </footer>
      </main>
      {rightOpen && (
        <aside className="pane right" aria-label={history ? 'History' : agents ? 'Agents' : 'Inspector'} data-docked={docked || undefined}>
          {mobile && <Heading title={rightTitle} apply={rightTitle==='Format' || rightTitle==='Chart'} close={()=>useWorkspace.getState().toggleRight()} />}
          <div className="sidebar-scroll">
            {history ? (
              <Suspense fallback={null}>
                <PartHistory tab={tab} />
              </Suspense>
            ) : agents ? (
              <Suspense fallback={null}>
                <AgentsPanel tabId={tab.id} />
              </Suspense>
            ) : (
              right
            )}
          </div>
          <Resizer side="right" />
        </aside>
      )}
    </div>
  )
}

const NO_PANELS = { left: false, right: false }

/** A side panel's width: the one dragged to (Resizer sets it on <html>), else the stylesheet's. */
export const panelWidth = (side: 'left' | 'right') => parseFloat(document.documentElement.style.getPropertyValue(`--${side}-w`)) || (side === 'left' ? 236 : 272)

/** A split view pane's name, over its document; the focused pane's is highlighted. */
function SplitHead({ tab }: { tab: DocTab }) {
  return (
    <div className="split-head">
      <KindIcon kind={tab.kind} size={13} />
      <span className="split-head-title" title={tab.path ?? tab.title}>
        {tab.title}
      </span>
      <IconButton
        label="Close this side"
        size="sm"
        onClick={(e) => {
          e.stopPropagation()
          const ws = useWorkspace.getState()
          const other = ws.split?.find((id) => id !== tab.id)
          if (other) ws.activate(other)
          void ws.splitWith(null)
        }}
      >
        <X size={13} />
      </IconButton>
    </div>
  )
}

/**
 * Kept for the editors that still pass a title: the inspector has no header row now. Its blocks
 * name themselves, and the toggle is in the title bar.
 */
export function InspectorHeader(_props: { kind: DocKind; children?: ReactNode }) {
  return null
}

/** Floating find box used by every editor, with a replace row for editors that can replace. */
export function FindBar({
  open,
  onClose,
  onQuery,
  onNext,
  onPrev,
  count,
  current,
  searching,
  placeholder = 'Find in document',
  replacing = false,
  onReplace,
  onReplaceAll,
  focusRequest,
}: {
  open: boolean
  onClose: () => void
  onQuery: (query: string) => void
  onNext: () => void
  onPrev: () => void
  count: number | null
  current: number | null
  /** True while an incremental search is still scanning remaining pages. */
  searching?: boolean
  placeholder?: string
  /** Opened by Find and replace: show the replace row. */
  replacing?: boolean
  /** Replace the current match. */
  onReplace?: (text: string) => void
  /** Replace every match. */
  onReplaceAll?: (text: string) => void
  /** Changes each time Find is asked for, so ⌘F with the bar already open goes back to it. */
  focusRequest?: number
}) {
  const input = useRef<HTMLInputElement>(null)
  const [query, setQuery] = useState('')
  const [replacement, setReplacement] = useState('')
  const [showReplace, setShowReplace] = useState(false)
  const canReplace = !!onReplace && !!onReplaceAll

  useEffect(() => {
    if (!open) return
    if (replacing && canReplace) setShowReplace(true)
    input.current?.focus()
    input.current?.select()
  }, [open, replacing, canReplace, focusRequest])

  if (!open) return null
  const escape = (e: React.KeyboardEvent) => {
    if (e.key !== 'Escape') return false
    e.preventDefault()
    onClose()
    return true
  }
  if(import.meta.env.VITE_MOBILE==='1')return <div className="m-find" role="search">
    <div className="m-search">
      {canReplace && <button aria-label={showReplace ? 'Hide replace' : 'Replace'} aria-expanded={showReplace}
        onMouseDown={e=>e.preventDefault()} onClick={()=>setShowReplace(v=>!v)}>{showReplace?<ChevronDown/>:<ChevronRight/>}</button>}
      <input ref={input} aria-label="Find" placeholder={placeholder} value={query} onChange={e=>{setQuery(e.target.value);onQuery(e.target.value)}} onKeyDown={e=>{if(e.key==='Enter')onNext();else escape(e)}}/>
      {query&&count!=null&&<small>{count?(current??0)+1:0} of {count}</small>}
      <button aria-label="Previous match" disabled={!count} onClick={onPrev}><ChevronLeft/></button>
      <button aria-label="Next match" disabled={!count} onClick={onNext}><ChevronRight/></button>
      <button aria-label="Close search" onClick={onClose}><X/></button>
    </div>
    {canReplace&&showReplace&&<>
      <label className="m-search"><input aria-label="Replace with" placeholder="Replace with" value={replacement} onChange={e=>setReplacement(e.target.value)}/></label>
      <div className="m-pair">
        <button className="m-apply" disabled={!count} onClick={()=>onReplace(replacement)}>Replace</button>
        <button className="m-apply" disabled={!count} onClick={()=>onReplaceAll(replacement)}>Replace all</button>
      </div>
    </>}
  </div>
  return (
    <div className="find-bar" role="search" data-searching={searching ? 'true' : undefined}>
      <div className="find-row">
        {canReplace ? (
          <IconButton label={showReplace ? 'Hide replace' : withKeys('Replace', 'replace')} size="sm" onClick={() => setShowReplace((v) => !v)}>
            {showReplace ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          </IconButton>
        ) : (
          <Search size={14} className="faint" />
        )}
        <input
          ref={input}
          value={query}
          placeholder={placeholder}
          aria-label="Find"
          spellCheck={false}
          onChange={(e) => {
            setQuery(e.currentTarget.value)
            onQuery(e.currentTarget.value)
          }}
          onKeyDown={(e) => {
            if (escape(e)) return
            // Enter that confirms an input method's candidate isn't a search.
            if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
              e.preventDefault()
              if (e.shiftKey) onPrev()
              else onNext()
            }
          }}
        />
        <span className="count">{query && count != null ? (count === 0 ? 'No results' : `${(current ?? 0) + 1} of ${count}`) : ''}</span>
        <IconButton label="Previous (⇧↩)" size="sm" onClick={onPrev} disabled={!count}>
          <ChevronUp size={14} />
        </IconButton>
        <IconButton label="Next (↩)" size="sm" onClick={onNext} disabled={!count}>
          <ChevronDown size={14} />
        </IconButton>
        <IconButton label="Close (Esc)" size="sm" onClick={onClose}>
          <X size={14} />
        </IconButton>
      </div>
      {canReplace && showReplace && (
        <div className="find-row">
          <span className="find-gap" />
          <input
            value={replacement}
            placeholder="Replace with"
            aria-label="Replace with"
            spellCheck={false}
            onChange={(e) => setReplacement(e.currentTarget.value)}
            onKeyDown={(e) => {
              if (escape(e)) return
              if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                e.preventDefault()
                if (!count) return
                if (e.metaKey || e.ctrlKey) onReplaceAll(replacement)
                else onReplace(replacement)
              }
            }}
          />
          <Button className="find-btn" title="Replace (↩)" disabled={!count} onClick={() => onReplace(replacement)}>
            Replace
          </Button>
          <Button className="find-btn" title={shortcut('Replace all (⌘↩)')} disabled={!count} onClick={() => onReplaceAll(replacement)}>
            All
          </Button>
        </div>
      )}
    </div>
  )
}

export function formatZoom(zoom: number) {
  return `${Math.round(zoom * 100)}%`
}

export function stepZoom(steps: readonly number[], current: number, dir: 'in' | 'out'): number | undefined {
  return dir === 'in'
    ? steps.find((z) => z > current + 0.001)
    : [...steps].reverse().find((z) => z < current - 0.001)
}

export function UndoRedoButtons({
  canUndo = true,
  canRedo = true,
  onUndo,
  onRedo,
  keepFocus,
}: {
  canUndo?: boolean
  canRedo?: boolean
  onUndo: () => void
  onRedo: () => void
  keepFocus?: boolean
}) {
  const onMouseDown = keepFocus ? (e: React.MouseEvent) => e.preventDefault() : undefined
  return (
    <>
      <IconButton label={shortcut('Undo (⌘Z)')} size="sm" disabled={!canUndo} onMouseDown={onMouseDown} onClick={onUndo}>
        <Undo2 size={14} />
      </IconButton>
      <IconButton label={shortcut('Redo (⇧⌘Z)')} size="sm" disabled={!canRedo} onMouseDown={onMouseDown} onClick={onRedo}>
        <Redo2 size={14} />
      </IconButton>
    </>
  )
}

/**
 * In dark mode, switches pages between dark and their real colors, to check how a document
 * prints (engine/pageColors.ts). Nothing in light mode, where pages are always real, or in a
 * `pdf` while PDFs keep their real pages.
 */
export function PageColorsButton({ pdf }: { pdf?: boolean }) {
  const dark = useWorkspace((s) => s.theme === 'dark')
  const real = useAppearance((s) => s.realPages)
  const pdfReal = useAppearance((s) => !!pdf && s.pdfRealPages)
  if (!dark || pdfReal) return null
  return (
    <>
      <IconButton label={real ? 'Dark pages' : 'Real page colors'} size="sm" active={real} onClick={() => useAppearance.getState().setRealPages(!real)}>
        <Contrast size={14} />
      </IconButton>
      <span className="sep" />
    </>
  )
}

export function ZoomControls({
  zoom,
  canZoomOut,
  canZoomIn,
  onZoomOut,
  onZoomIn,
  onReset,
  resetLabel = 'Fit to window (⌘0)',
}: {
  zoom: number
  canZoomOut: boolean
  canZoomIn: boolean
  onZoomOut: () => void
  onZoomIn: () => void
  onReset: () => void
  resetLabel?: string
}) {
  if (import.meta.env.VITE_MOBILE === '1') return null
  return (
    <>
      <IconButton label={shortcut('Zoom out (⌘−)')} size="sm" onClick={onZoomOut} disabled={!canZoomOut}>
        <Minus size={14} />
      </IconButton>
      <IconButton label={shortcut(resetLabel)} size="sm" className="readout" aria-label={formatZoom(zoom)} onClick={onReset}>
        {formatZoom(zoom)}
      </IconButton>
      <IconButton label={shortcut('Zoom in (⌘+)')} size="sm" onClick={onZoomIn} disabled={!canZoomIn}>
        <Plus size={14} />
      </IconButton>
    </>
  )
}
