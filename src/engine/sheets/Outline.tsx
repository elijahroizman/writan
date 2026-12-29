import { useLayoutEffect, useRef } from 'react'
import type React from 'react'
import { columnName, HEAD_H, HEAD_W, type Geometry, type Group, type SheetsEngine } from './engine'

/** The room for each level of groups, in pixels. */
const LEVEL = 15

const depth = (groups: Group[] | undefined) => groups?.reduce((n, g) => Math.max(n, g.level), 0) ?? 0
/** How wide the strip for a sheet's groups is: a place for each level, and one for what's in none. */
const strip = (groups: Group[] | undefined) => (groups?.length ? (depth(groups) + 1) * LEVEL + 4 : 0)

/** The room the groups of rows take beside a sheet, and those of columns above it. */
export const outlineRoom = (g: Geometry): [width: number, height: number] => [strip(g.info.rowGroups), strip(g.info.colGroups)]

/** The groups of a sheet's rows and columns: a line along each one, and a button to fold it, beside the
 * grid's headings and scrolling with them. */
export function Outline({ engine, sheet, g, z, pinned, scroller, view }: {
  engine: SheetsEngine
  sheet: number
  g: Geometry
  z: number
  /** The rows and columns that stay put. */
  pinned: [number, number]
  scroller: React.RefObject<HTMLDivElement | null>
  /** The rows and columns in view, which the others are left out for. */
  view: { r0: number; r1: number; c0: number; c1: number }
}) {
  const [width, height] = outlineRoom(g)
  if (!width && !height) return null
  const { rowGroups = [], colGroups = [], summaryAbove, summaryLeft } = g.info
  const side = (rows: boolean) => {
    const groups = rows ? rowGroups : colGroups
    if (!groups.length) return null
    const [pin, from, to] = rows ? [pinned[0], view.r0, view.r1] : [pinned[1], view.c0, view.c1]
    const pos = (i: number) => (rows ? g.y(i) : g.x(i)) * z
    const props = { groups, rows, rtl: g.rtl, readOnly: engine.readOnly, count: rows ? g.info.rows : g.info.cols, before: !!(rows ? summaryAbove : summaryLeft), pos, onFold: (group: Group) => engine.afterCommands(() => engine.run({ cmd: 'foldGroup', sheet, rows, level: group.level, start: group.start, fold: !group.folded })) }
    const fixed = pos(pin)
    const head = rows ? HEAD_H + height : HEAD_W + width
    const area = (start: number, size?: number): React.CSSProperties =>
      rows
        ? { insetInlineStart: 0, width, top: head + start, ...(size === undefined ? { bottom: 0 } : { height: size }) }
        : { top: 0, height, insetInlineStart: head + start, ...(size === undefined ? { insetInlineEnd: 0 } : { width: size }) }
    return (
      <>
        <div className="sg-levels" style={rows ? { insetInlineStart: 2, top: height, height: HEAD_H, width } : { top: 2, insetInlineStart: width, width: HEAD_W, height, flexDirection: 'column' }}>
          {Array.from({ length: depth(groups) + 1 }, (_, i) => (
            <button
              key={i}
              type="button"
              tabIndex={-1}
              disabled={engine.readOnly}
              aria-label={`Show ${i + 1} ${i ? 'levels' : 'level'} of ${rows ? 'rows' : 'columns'}`}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => engine.afterCommands(() => engine.run({ cmd: 'showLevels', sheet, rows, level: i + 1 }))}
            >
              {i + 1}
            </button>
          ))}
        </div>
        <div className="sg-strip edge" style={rows ? { insetInlineStart: width - 1, top: height, bottom: 0, width: 1 } : { insetInlineStart: width, insetInlineEnd: 0, top: height - 1, height: 1 }} />
        {pin > 0 && <Strip {...props} style={area(0, fixed)} from={0} to={pin} offset={0} />}
        <Strip {...props} style={area(fixed)} from={from} to={to} offset={fixed} scroller={scroller} />
      </>
    )
  }
  return (
    <div className="sg-outline" dir={g.rtl ? 'rtl' : 'ltr'}>
      <div className="sg-strip" style={{ insetInlineStart: 0, top: 0, width: width || HEAD_W, height: height || HEAD_H }} />
      {side(true)}
      {side(false)}
    </div>
  )
}

function Strip({ groups, rows, rtl, readOnly, count, before, pos, onFold, style, from, to, offset, scroller }: {
  groups: Group[]
  rows: boolean
  rtl: boolean
  readOnly: boolean
  /** How many rows or columns the sheet shows. */
  count: number
  /** The line that sums a group up is before it. */
  before: boolean
  pos: (line: number) => number
  onFold: (group: Group) => void
  style: React.CSSProperties
  from: number
  to: number
  /** Where it starts in the sheet, in pixels. */
  offset: number
  /** What it scrolls with. */
  scroller?: React.RefObject<HTMLDivElement | null>
}) {
  const inner = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = scroller?.current
    const follow = () => {
      const by = el ? (rows ? el.scrollTop : el.scrollLeft) : 0
      const start = rows || !rtl ? offset : -offset
      inner.current!.style.transform = rows ? `translateY(${-by - start}px)` : `translateX(${-by - start}px)`
    }
    follow()
    el?.addEventListener('scroll', follow, { passive: true })
    return () => el?.removeEventListener('scroll', follow)
  }, [scroller, rows, rtl, offset])
  const place = (across: number, along: number, size: [number, number]): React.CSSProperties =>
    rows ? { insetInlineStart: across, top: along, width: size[0], height: size[1] } : { top: across, insetInlineStart: along, height: size[0], width: size[1] }
  const name = (i: number) => (rows ? String(i + 1) : columnName(i))
  return (
    <div className={`sg-strip ${rows ? '' : 'cols'}`} style={style}>
      <div ref={inner}>
        {groups.map((group) => {
          const { level, start, end, folded } = group
          if (end + 1 < from || start - 1 > to) return null
          const across = (level - 1) * LEVEL + 2
          const summary = before ? start - 1 : end + 1
          const [a, b] = [pos(start), pos(end + 1)]
          // The button is on the line that sums it up, or at that end of the group when the sheet has none there.
          const none = summary < 0 || summary >= count
          const [s0, s1] = [pos(summary), pos(summary + 1)]
          const middle = !none ? (s0 + s1) / 2 : before ? a + LEVEL / 2 : b - LEVEL / 2
          // One in a folded group is folded away with it, and so is its button.
          const shows = none ? !groups.some((g) => g.folded && g.level < level && g.start <= start && g.end >= end) : s1 > s0
          return (
            <span key={`${level}:${start}`}>
              {!folded && <i className={before ? 'before' : ''} style={place(across + LEVEL / 2 - 1, before ? Math.min(a, middle) : a + 2, [7, before ? b - Math.min(a, middle) - 2 : Math.max(0, middle - a - 2)])} />}
              {shows && (
                <button
                  type="button"
                  tabIndex={-1}
                  disabled={readOnly}
                  aria-label={`${folded ? 'Open' : 'Fold'} ${rows ? 'rows' : 'columns'} ${name(start)} to ${name(end)}`}
                  aria-expanded={!folded}
                  style={place(across + 1, middle - 6, [12, 12])}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => onFold(group)}
                >
                  <svg viewBox="0 0 12 12" aria-hidden="true">
                    <path d={folded ? 'M3 6h6M6 3v6' : 'M3 6h6'} />
                  </svg>
                </button>
              )}
            </span>
          )
        })}
      </div>
    </div>
  )
}
