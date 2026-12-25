import { ChevronRight, File, Folder, FolderOpen } from 'lucide-react'
import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { kindFromPath } from '../lib/kinds'
import type { DirEntry } from '../lib/platform'
import { revealInFinder } from '../lib/platform'
import { displayPath, isRemotePath } from '../lib/remote'
import { useFolder } from '../state/folder'
import { useWorkspace } from '../state/workspace'
import { KindIcon } from './ui'

export type Menu = { x: number; y: number; entry: DirEntry }

/** One line of the folder sidebar: a file or folder, or a note such as “This folder is empty.” `at` is its place among the `of` entries of its folder. */
export type Row = { key: string; depth: number; entry: DirEntry; at: number; of: number; open?: boolean; detail?: string } | { key: string; depth: number; note: string }

/** Rows drawn past each edge of what's in view. The next ones are drawn once fewer than half of these are left. */
const SPARE = 10
/** A list this short is drawn whole: that costs little, and then scrolling it draws nothing. */
const SHORT = 150

/** Where each row starts, in pixels from the top. Rows in subfolders touch, and there's a pixel around the others. */
function place(rows: readonly Row[], heights: { row: number; note: number }) {
  const tops = new Float64Array(rows.length)
  let y = 0
  for (let i = 0; i < rows.length; i++) {
    if (i && !(rows[i].depth && rows[i - 1].depth)) y += 1
    tops[i] = y
    y += heightOf(rows[i], heights)
  }
  return tops
}
const heightOf = (row: Row, heights: { row: number; note: number }) => ('note' in row ? heights.note : heights.row)

/** The last row that starts at or above `y`. */
function rowAt(tops: Float64Array, y: number) {
  let low = 0
  let high = tops.length - 1
  while (low < high) {
    const mid = (low + high + 1) >> 1
    if (tops[mid] <= y) low = mid
    else high = mid - 1
  }
  return low
}

/**
 * The folder sidebar's rows. In a long list, only those near what's in view are in the page, so a
 * folder of 10,000 files costs what one of 100 does. The first and last row and the ones beside the
 * focused row are always there too, so Tab goes through every row, in and out at either end.
 */
export const Rows = memo(function Rows({
  rows,
  still = false,
  activePath,
  openPaths,
  onMenu,
}: {
  rows: readonly Row[]
  /** Keep what's in view where it is when rows come or go above it. */
  still?: boolean
  activePath: string | null
  openPaths: ReadonlySet<string>
  onMenu(m: Menu): void
}) {
  const treeRef = useRef<HTMLDivElement>(null)
  // Until they're measured: the window's height is always enough, and explorer.css's usual heights.
  const [view, setView] = useState(() => ({ top: 0, height: window.innerHeight }))
  const [heights, setHeights] = useState({ row: 30, note: 29 })
  const [focused, setFocused] = useState<string | null>(null)
  const tops = useMemo(() => place(rows, heights), [rows, heights])

  const last = rows.length - 1
  const short = rows.length <= SHORT
  const from = short ? 0 : Math.max(0, rowAt(tops, view.top) - SPARE)
  const to = short ? last : Math.min(last, rowAt(tops, view.top + view.height) + SPARE)
  // Tab can't stop at a note, so it needs the row past it.
  const pastNotes = (i: number, step: 1 | -1) => {
    while (rows[i] && 'note' in rows[i]) i += step
    return i
  }
  const drawn = new Set([0, last, pastNotes(last, -1)])
  for (let i = from; i <= to; i++) drawn.add(i)
  const focus = focused === null ? -1 : rows.findIndex((r) => r.key === focused)
  if (focus >= 0) for (const i of [pastNotes(focus - 1, -1), focus, pastNotes(focus + 1, 1)]) drawn.add(i)
  else if (focused !== null) setFocused(null)

  const now = useRef({ tops, from, to })
  now.current = { tops, from, to }
  /** The rows last drawn, and what part of them is in view, kept so drawing needn't ask the page to lay itself out. */
  const seen = useRef({ rows, tops, ...view })

  /** Draws the rows that came into view, if there are any: before the browser paints, with `atOnce`. */
  const look = useCallback((atOnce = false) => {
    const { tops, from, to } = now.current
    const { top, height } = seen.current
    const spare = SPARE / 2
    if ((from === 0 || rowAt(tops, top) - from >= spare) && (to === tops.length - 1 || to - rowAt(tops, top + height) >= spare)) return
    const draw = () => setView({ top, height })
    if (atOnce) flushSync(draw)
    else draw()
  }, [])

  useLayoutEffect(() => {
    const tree = treeRef.current!
    const was = seen.current
    let { top } = was
    if (top > 0 && was.tops !== tops) {
      for (let i = rowAt(was.tops, top); still && i < was.rows.length && was.tops[i] < top + was.height; i++) {
        const { key } = was.rows[i]
        const to = rows[i]?.key === key ? i : rows.findIndex((r) => r.key === key)
        if (to < 0) continue
        tree.scrollTop = top + tops[to] - was.tops[i]
        break
      }
      top = tree.scrollTop
    }
    seen.current = { rows, tops, top, height: was.height }
    look()
  }, [rows, tops, still, look])

  /** Notes what part of the list is in view. While focus mode hides it, it has no height or place, and may come back as tall as the window. */
  const see = useCallback(() => {
    const tree = treeRef.current!
    if (tree.clientHeight) seen.current.top = tree.scrollTop
    seen.current.height = tree.clientHeight || window.innerHeight
  }, [])
  useEffect(() => {
    const tree = treeRef.current!
    const onView = () => {
      see()
      look(true)
    }
    tree.addEventListener('scroll', onView, { passive: true })
    window.addEventListener('resize', onView)
    return () => {
      tree.removeEventListener('scroll', onView)
      window.removeEventListener('resize', onView)
    }
  }, [see, look])
  // Text zoom and themes change how tall a row is, and a note can wrap.
  const row = rows[0]?.key
  let note: string | undefined
  for (const i of drawn) if (rows[i] && 'note' in rows[i]) note ??= rows[i].key
  useLayoutEffect(() => {
    const tree = treeRef.current!
    const measured = { row: tree.querySelector('.explorer-row'), note: tree.querySelector('.explorer-empty') }
    // In the pixels margins and scrolling use, whatever CSS `zoom` a theme sets, and with their fraction. A hidden one has none.
    const height = (el: Element | null, was: number) => (el && parseFloat(getComputedStyle(el).height)) || was
    // React draws what this changes after the observer is done: drawn inside it, the rows could set it off again.
    const resized = new ResizeObserver(() => {
      see()
      setHeights((was) => {
        const next = { row: height(measured.row, was.row), note: height(measured.note, was.note) }
        return Math.abs(next.row - was.row) < 0.1 && Math.abs(next.note - was.note) < 0.1 ? was : next
      })
      look()
    })
    for (const el of [tree, measured.row, measured.note]) if (el) resized.observe(el)
    return () => resized.disconnect()
  }, [row, note, see, look])

  let bottom = 0
  return (
    <div
      ref={treeRef}
      className="explorer-tree"
      role="tree"
      onBlur={(e) => {
        // Going to another row, that row has to stay until it has the focus. And a row keeps the focus
        // when the whole window loses it.
        if (document.activeElement !== e.target && !e.currentTarget.contains(e.relatedTarget)) setFocused(null)
      }}
    >
      {[...drawn]
        .filter((i) => i >= 0 && i <= last)
        .sort((a, b) => a - b)
        .map((i) => {
          const row = rows[i]
          // The space above a row stands in for the rows that aren't drawn.
          const space = tops[i] - bottom
          bottom = tops[i] + heightOf(row, heights)
          if ('note' in row) {
            return (
              <p key={row.key} className="explorer-empty faint" style={{ marginTop: space }}>
                {row.note}
              </p>
            )
          }
          const { entry, depth, at, of } = row
          const shared = { entry, depth, at, of, space, onMenu, onFocus: setFocused }
          return entry.isDir ? (
            <DirRow key={row.key} {...shared} open={!!row.open} />
          ) : (
            <FileRow key={row.key} {...shared} detail={row.detail} active={activePath === entry.path} open={openPaths.has(entry.path)} />
          )
        })}
    </div>
  )
})

interface RowProps {
  entry: DirEntry
  depth: number
  at: number
  of: number
  space: number
  open: boolean
  onMenu(m: Menu): void
  onFocus(path: string): void
}

/** What a file's row and a folder's have in common. The rows aren't nested in the page, so each says where it is in the tree. */
const treeItem = ({ entry, depth, at, of, space, onMenu, onFocus }: RowProps, indent: number) => ({
  type: 'button' as const,
  role: 'treeitem',
  'aria-level': depth + 1,
  'aria-posinset': at,
  'aria-setsize': of,
  style: { marginTop: space, paddingLeft: 8 + depth * 16 + indent },
  onFocus: () => onFocus(entry.path),
  onContextMenu: (e: React.MouseEvent) => {
    e.preventDefault()
    onMenu({ x: e.clientX, y: e.clientY, entry })
  },
})

const DirRow = memo(function DirRow(props: RowProps) {
  const { entry, open } = props
  return (
    <button {...treeItem(props, 0)} aria-expanded={open} className="explorer-row dir" onClick={() => useFolder.getState().toggleDir(entry.path)}>
      <ChevronRight size={13} className={`explorer-chevron ${open ? 'open' : ''}`} />
      {open ? <FolderOpen size={14} /> : <Folder size={14} />}
      <span className="explorer-name">{entry.name}</span>
    </button>
  )
})

const FileRow = memo(function FileRow(props: RowProps & { detail?: string; active: boolean }) {
  const { entry, detail, active, open } = props
  const kind = kindFromPath(entry.name)
  return (
    <button
      {...treeItem(props, 18)}
      className={`explorer-row file ${active ? 'active' : ''} ${open ? 'open' : ''} ${kind ? '' : 'other'}`}
      title={displayPath(entry.path)}
      onClick={() => kind && void useWorkspace.getState().openPaths([entry.path])}
      onDoubleClick={() => !kind && !isRemotePath(entry.path) && void revealInFinder(entry.path)}
    >
      <span className="explorer-icon">
        {kind ? <KindIcon kind={kind} size={14} /> : <File size={14} />}
      </span>
      <span className="explorer-name">{entry.name}</span>
      {detail && <span className="explorer-detail">{detail}</span>}
    </button>
  )
})
