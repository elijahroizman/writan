import { PanelLeft, PanelRight, Search, X, CircleX, ChevronUp, ChevronDown, ChevronRight } from 'lucide-react'
import type { ReactNode } from 'react'
import { useEffect, useRef, useState } from 'react'
import type { DocKind } from '../lib/kinds'
import type { DocTab } from '../state/workspace'
import { useWorkspace } from '../state/workspace'
import { withKeys } from '../state/shortcuts'
import { isMobile, shortcut } from '../lib/platform'
import { revealFindMatch } from '../mobile/findReveal'
import { SectionTabs } from '../mobile/SectionTabs'
import { isSoloSection, useMobile } from '../mobile/store'
import { Button, DocBadge, IconButton } from './ui'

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

/**
 * Three-pane layout shared by every editor: a navigation sidebar on the left,
 * the document in the middle, and an inspector on the right. Which panels are
 * open is remembered per document type.
 */
export function Workbench({
  tab,
  left,
  leftFooter,
  right,
  children,
}: {
  tab: DocTab
  left?: ReactNode
  leftFooter?: ReactNode
  right?: ReactNode
  children: ReactNode
}) {
  // In split view the panels start hidden, to leave room for both documents.
  const split = useWorkspace((s) => (s.split?.includes(tab.id) ? (s.splitPanels[tab.id] ?? NO_PANELS) : null))
  const leftShown = useWorkspace((s) => s.leftOpen[tab.kind])
  const rightShown = useWorkspace((s) => s.rightOpen[tab.kind])
  const leftOpen = left != null && (split ? split.left : leftShown)
  const rightOpen = right != null && (split ? split.right : rightShown)
  const toggleLeft = (kind: DocKind) => useWorkspace.getState().toggleLeft(kind, tab.id)
  const toggleRight = (kind: DocKind) => useWorkspace.getState().toggleRight(kind, tab.id)

  return (
    <div className="workbench">
      {leftOpen && (
        <aside className="pane left" aria-label="Sidebar">
          <div className="sidebar-header">
            {/* A phone's sheet says what it shows, like its Format sheet; the desktop names the file. */}
            {!isMobile && <DocBadge kind={tab.kind} />}
            <span className="title" title={tab.path ?? tab.title}>
              {isMobile ? (NAVIGATOR_TITLES[tab.kind] ?? 'Outline') : tab.title}
            </span>
            {/* On a phone the sidebar is a sheet, closed like one. */}
            <IconButton label={isMobile ? 'Close' : 'Hide sidebar (⌘\\)'} onClick={() => toggleLeft(tab.kind)}>
              {isMobile ? <X size={18} /> : <PanelLeft size={16} />}
            </IconButton>
          </div>
          <div className="sidebar-scroll">{left}</div>
          {leftFooter && <div className="sidebar-footer">{leftFooter}</div>}
          <Resizer side="left" />
        </aside>
      )}
      <main className="canvas">
        {(!leftOpen && left != null) || (!rightOpen && right != null) ? (
          <div className="canvas-toggles">
            {!leftOpen && left != null ? (
              <IconButton label="Show sidebar (⌘\)" onClick={() => toggleLeft(tab.kind)}>
                <PanelLeft size={16} />
              </IconButton>
            ) : (
              <span />
            )}
            {!rightOpen && right != null && (
              <IconButton label="Show inspector (⌥⌘\)" onClick={() => toggleRight(tab.kind)}>
                <PanelRight size={16} />
              </IconButton>
            )}
          </div>
        ) : null}
        {children}
      </main>
      {rightOpen && (
        <aside className="pane right" aria-label="Inspector">
          {/* A phone's inspector is a sheet: its sections are tabs rather than a long scroll. */}
          {isMobile ? <SectionTabs kind={tab.kind}>{right}</SectionTabs> : <div className="sidebar-scroll">{right}</div>}
          <Resizer side="right" />
        </aside>
      )}
    </div>
  )
}

const NO_PANELS = { left: false, right: false }

/** What a phone's left sheet is called, by what it lists. */
const NAVIGATOR_TITLES: Partial<Record<DocKind, string>> = { xlsx: 'Sheets', pptx: 'Slides', pdf: 'Pages' }

/** Inspector header row with the panel toggle, mirroring the left sidebar header. */
export function InspectorHeader({ kind, children }: { kind: DocKind; children?: ReactNode }) {
  const toggleRight = useWorkspace((s) => s.toggleRight)
  // On a phone, a section that's a sheet of its own (Word's Comments) titles the sheet.
  const solo = useMobile((s) => (isMobile && isSoloSection(kind, s.inspectorTab) ? s.inspectorTab : null))
  return (
    <div className="sidebar-header inspector-header">
      <div className="title">{solo ?? children}</div>
      <IconButton label={isMobile ? 'Close' : 'Hide inspector (⌥⌘\\)'} onClick={() => toggleRight(kind)}>
        {isMobile ? <X size={18} /> : <PanelRight size={16} />}
      </IconButton>
    </div>
  )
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
  const bar = useRef<HTMLDivElement>(null)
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

  // On a phone the editor's own scrolling can leave the match under Find or the pill.
  useEffect(() => {
    if (!open || !isMobile || !count) return
    return revealFindMatch(bar.current)
  }, [open, count, current])

  if (!open) return null
  const escape = (e: React.KeyboardEvent) => {
    if (e.key !== 'Escape') return false
    e.preventDefault()
    onClose()
    return true
  }
  return (
    <div className="find-bar" role="search" ref={bar}>
      <div className="find-row">
        {isMobile ? (
          // A phone's Find looks the same in every editor: magnifier, field, count, up and down,
          // Done. Where it can replace, the magnifier is a button that shows Replace under it.
          canReplace ? (
            <button type="button" className="find-lead" aria-label={showReplace ? 'Hide replace' : 'Replace'} aria-expanded={showReplace} data-on={showReplace || undefined} onClick={() => setShowReplace((v) => !v)}>
              <Search size={17} />
            </button>
          ) : (
            <span className="find-lead">
              <Search size={17} />
            </span>
          )
        ) : canReplace ? (
          <IconButton label={showReplace ? 'Hide replace' : withKeys('Replace', 'replace')} size="sm" onClick={() => setShowReplace((v) => !v)}>
            {showReplace ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
          </IconButton>
        ) : (
          <Search size={14} className="faint" />
        )}
        <input
          ref={input}
          value={query}
          placeholder={isMobile ? 'Find' : placeholder}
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
        {isMobile && query && (
          <button
            type="button"
            className="find-clear"
            aria-label="Clear"
            onClick={() => {
              setQuery('')
              onQuery('')
              input.current?.focus()
            }}
          >
            <CircleX size={17} />
          </button>
        )}
        <span className="count">{query && count != null ? (count === 0 ? 'No results' : `${(current ?? 0) + 1} of ${count}`) : ''}</span>
        <IconButton label={isMobile ? 'Previous' : 'Previous (⇧↩)'} size="sm" onClick={onPrev} disabled={!count}>
          <ChevronUp size={isMobile ? 20 : 14} />
        </IconButton>
        <IconButton label={isMobile ? 'Next' : 'Next (↩)'} size="sm" onClick={onNext} disabled={!count}>
          <ChevronDown size={isMobile ? 20 : 14} />
        </IconButton>
        {isMobile ? (
          <button type="button" className="find-done" onClick={onClose}>
            Done
          </button>
        ) : (
          <IconButton label="Close (Esc)" size="sm" onClick={onClose}>
            <X size={14} />
          </IconButton>
        )}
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
