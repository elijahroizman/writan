// The version timeline: every version on one line, oldest on the left, grouped by day. Version
// history (VersionHistory.tsx) scrubs a whole file's versions with it, and a part's history
// (PartHistory.tsx) the versions where one paragraph, slide or range changed.

import './version-history.css'
import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { FileVersion } from '../lib/platform'
import { IconButton } from './ui'

const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString()

/** "Today", "Yesterday", or the date, long ("Wednesday 18 November") or short ("18 Nov"). */
export function dayName(time: number, short = false) {
  const d = new Date(time)
  const today = new Date()
  if (sameDay(d, today)) return 'Today'
  if (sameDay(d, new Date(Date.now() - 86_400_000))) return 'Yesterday'
  const year = d.getFullYear() === today.getFullYear() ? undefined : 'numeric'
  return short ? d.toLocaleDateString(undefined, { month: 'short', day: 'numeric', year }) : d.toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric', year })
}

export const timeOf = (time: number) => new Date(time).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })

/** "Today at 10:27", "Wednesday 18 November at 10:39". */
export const whenOf = (time: number) => `${dayName(time)} at ${timeOf(time)}`

/**
 * Every version on one line, oldest on the left, grouped by day. Click or drag along it to scrub
 * through them; the arrow keys step one at a time. Those in `found` are marked.
 */
export function Timeline({ versions, index, onPick, found, label = 'Versions, oldest to newest' }: { versions: FileVersion[]; index: number; onPick: (index: number) => void; found?: ReadonlySet<string>; label?: string }) {
  const track = useRef<HTMLDivElement>(null)
  const [hover, setHover] = useState<number | null>(null)
  const n = versions.length
  const days = useMemo(() => {
    const oldestFirst = [...versions].reverse()
    const out: { label: string; from: number; items: FileVersion[] }[] = []
    oldestFirst.forEach((v, i) => {
      const label = dayName(v.time, true)
      if (out[out.length - 1]?.label === label) out[out.length - 1].items.push(v)
      else out.push({ label, from: i, items: [v] })
    })
    return out
  }, [versions])
  const pos = n - 1 - index
  const tickCenters = useRef<number[] | null>(null)
  useEffect(() => {
    tickCenters.current = null
  }, [versions])

  const readCenters = () => {
    const ticks = [...(track.current?.querySelectorAll<HTMLElement>('.vh-tick') ?? [])]
    return ticks.map((t) => {
      const r = t.getBoundingClientRect()
      return r.left + r.width / 2
    })
  }

  /** The version (newest-first index) nearest a point on the track. */
  const at = (x: number) => {
    const centers = tickCenters.current ?? readCenters()
    let best = 0
    let dist = Infinity
    for (let i = 0; i < centers.length; i++) {
      const d = Math.abs(centers[i] - x)
      if (d < dist) {
        dist = d
        best = i
      }
    }
    return n - 1 - best
  }

  const hovered = hover !== null && hover !== index ? versions[hover] : null
  const tickLeft = (i: number) => {
    const el = track.current?.querySelectorAll<HTMLElement>('.vh-tick')[n - 1 - i]
    const box = track.current?.getBoundingClientRect()
    if (!el || !box) return 0
    const r = el.getBoundingClientRect()
    return r.left + r.width / 2 - box.left
  }
  const v = versions[index]

  return (
    <div className="vh-time">
      <IconButton label="Older (←)" size="sm" disabled={index >= n - 1} onClick={() => onPick(index + 1)}>
        <ChevronLeft size={16} />
      </IconButton>
      <div
        ref={track}
        className="vh-track"
        role="slider"
        tabIndex={0}
        aria-label={label}
        aria-valuemin={1}
        aria-valuemax={n}
        aria-valuenow={pos + 1}
        aria-valuetext={v ? `${whenOf(v.time)}${v.label ? `, ${v.label}` : ''}${found?.has(v.id) ? ', has the text' : ''}` : undefined}
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId)
          e.currentTarget.focus()
          tickCenters.current = readCenters()
          onPick(at(e.clientX))
        }}
        onPointerMove={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            onPick(at(e.clientX))
            setHover(null)
          } else {
            tickCenters.current ??= readCenters()
            setHover(at(e.clientX))
          }
        }}
        onPointerUp={() => {
          tickCenters.current = null
        }}
        onPointerCancel={() => {
          tickCenters.current = null
        }}
        onPointerLeave={() => {
          tickCenters.current = null
          setHover(null)
        }}
      >
        {days.map((d) => (
          <div key={d.from} className="vh-dayrun" style={{ flexGrow: d.items.length }}>
            <div className="vh-ticks">
              {d.items.map((item, j) => {
                const i = n - 1 - (d.from + j)
                return <span key={item.id} className="vh-tick" data-on={i === index || undefined} data-named={!!item.label || undefined} data-found={found?.has(item.id) || undefined} />
              })}
            </div>
            <span className="vh-daylabel" data-short={/\d/.test(d.label) ? new Date(d.items[0].time).getDate() : d.label}>
              <span>{d.label}</span>
            </span>
          </div>
        ))}
        {hovered && (
          <span className="vh-tip" style={{ left: tickLeft(hover!) }}>
            {hovered.label ? <strong>{hovered.label}</strong> : null}
            {`${dayName(hovered.time, true)}, ${timeOf(hovered.time)}`}
          </span>
        )}
      </div>
      <IconButton label="Newer (→)" size="sm" disabled={index <= 0} onClick={() => onPick(index - 1)}>
        <ChevronRight size={16} />
      </IconButton>
      <span className="vh-count">{`${pos + 1} of ${n}`}</span>
    </div>
  )
}
