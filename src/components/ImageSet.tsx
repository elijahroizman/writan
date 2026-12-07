// The sidebar of pictures opened together (see `group` in state/workspace.ts): each one's
// thumbnail, in the order Export as PDF puts them. Click one to bring it to the front, drag one to
// move it, and Export as PDF makes a PDF with a page for each.

import './image-set.css'
import { FileDown, X } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import type { DocTab } from '../state/workspace'
import { ensureTabLoaded, getEditor, onEdited, useWorkspace } from '../state/workspace'
import { exportImageSet } from '../lib/imageSet'
import { PICTURE_MIME, pictureFormat, rasterDimensions, type PictureFormat } from '../lib/images/formats'
import { Button, DocBadge, KindIcon } from './ui'
import { Resizer } from './Workbench'

/** Matches `.image-set-item` (120px thumb + padding + gap + 1-line title) + 4px list gap. */
const DEFAULT_ITEM_STRIDE = 158
const LIST_PAD_TOP = 10
const LIST_PAD_BOTTOM = 10
const LIST_GAP = 4
const OVERSCAN = 4

export function ImageSetSidebar({ group, members, activeId }: { group: string; members: DocTab[]; activeId: string }) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const [drag, setDrag] = useState<{ id: string; to: number } | null>(null)
  const [exporting, setExporting] = useState(false)
  const [viewport, setViewport] = useState({ scrollTop: 0, height: 900 })
  const [itemStride, setItemStride] = useState(DEFAULT_ITEM_STRIDE)

  useEffect(() => {
    const scroller = scrollRef.current
    if (!scroller) return
    const sync = () => setViewport({ scrollTop: scroller.scrollTop, height: scroller.clientHeight || 900 })
    sync()
    scroller.addEventListener('scroll', sync, { passive: true })
    const ro = typeof ResizeObserver !== 'undefined' ? new ResizeObserver(sync) : null
    ro?.observe(scroller)
    return () => {
      scroller.removeEventListener('scroll', sync)
      ro?.disconnect()
    }
  }, [])

  // Measure actual item stride once the first thumbnail row is mounted.
  useEffect(() => {
    const first = listRef.current?.querySelector<HTMLElement>('.image-set-item')
    if (!first) return
    const measured = Math.round(first.getBoundingClientRect().height + LIST_GAP)
    if (measured > 40 && Math.abs(measured - itemStride) >= 1) setItemStride(measured)
  }, [members.length, itemStride])

  const activeIndex = members.findIndex((t) => t.id === activeId)

  // The picture in front stays in view, as when ↑ and ↓ step through them.
  useEffect(() => {
    const scroller = scrollRef.current
    if (!scroller || activeIndex < 0) return
    const existing = listRef.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(activeId)}"]`)
    if (existing) {
      existing.scrollIntoView({ block: 'nearest' })
      return
    }
    const top = LIST_PAD_TOP + activeIndex * itemStride
    const bottom = top + itemStride - LIST_GAP
    if (top < scroller.scrollTop) scroller.scrollTop = top
    else if (bottom > scroller.scrollTop + scroller.clientHeight) scroller.scrollTop = Math.max(0, bottom - scroller.clientHeight)
  }, [activeId, activeIndex, itemStride])

  const activate = (id: string) => useWorkspace.getState().activate(id)

  const total = members.length
  const visibleStart = Math.max(0, Math.floor(Math.max(0, viewport.scrollTop - LIST_PAD_TOP) / itemStride) - OVERSCAN)
  const visibleEnd = Math.min(total, Math.ceil((viewport.scrollTop + viewport.height - LIST_PAD_TOP) / itemStride) + OVERSCAN)
  const visibleMembers = members.slice(visibleStart, visibleEnd)
  const topSpacer = visibleStart * itemStride
  const bottomSpacer = Math.max(0, (total - visibleEnd) * itemStride)

  /** Where a drop at `y` goes: before the picture whose middle is below it. */
  const targetAt = (y: number) => {
    const list = listRef.current!
    const items = [...list.querySelectorAll<HTMLElement>('.image-set-item')]
    for (const el of items) {
      const r = el.getBoundingClientRect()
      if (y < r.top + r.height / 2) {
        const idx = Number(el.dataset.index)
        return Number.isFinite(idx) ? idx : 0
      }
    }
    if (items.length) {
      const lastIdx = Number(items[items.length - 1].dataset.index)
      if (Number.isFinite(lastIdx)) return Math.min(total, lastIdx + 1)
    }
    const relY = y - list.getBoundingClientRect().top - LIST_PAD_TOP
    return Math.max(0, Math.min(total, Math.floor(relY / itemStride)))
  }

  const startDrag = (e: React.PointerEvent, id: string, index: number) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest('.image-set-close')) return
    const startY = e.clientY
    const scroller = scrollRef.current
    let dragging = false
    let target = index
    let lastY = startY
    let auto = 0
    const place = () => {
      target = targetAt(lastY)
      setDrag({ id, to: target })
    }
    // Near the top or bottom edge, the list scrolls to reach pictures out of view.
    const scrollStep = () => {
      if (scroller) {
        const r = scroller.getBoundingClientRect()
        const step = lastY < r.top + 40 ? -14 : lastY > r.bottom - 40 ? 14 : 0
        if (step) {
          scroller.scrollTop += step
          place()
        }
      }
      auto = requestAnimationFrame(scrollStep)
    }
    const move = (ev: PointerEvent) => {
      lastY = ev.clientY
      if (!dragging && Math.abs(ev.clientY - startY) < 6) return
      if (!dragging) {
        dragging = true
        auto = requestAnimationFrame(scrollStep)
      }
      place()
    }
    const up = () => {
      cancelAnimationFrame(auto)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
      setDrag(null)
      if (!dragging) return
      const to = target > index ? target - 1 : target
      if (to !== index) useWorkspace.getState().moveInGroup(id, to)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
  }

  const step = (index: number, delta: number) => {
    const next = members[index + delta]
    if (!next) return
    activate(next.id)
    requestAnimationFrame(() => {
      listRef.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(next.id)}"]`)?.focus()
    })
  }

  return (
    <aside className="pane left image-set-pane" aria-label="Images">
      <div className="sidebar-header">
        <DocBadge kind="image" />
        <span className="title">{members.length === 1 ? '1 image' : `${members.length} images`}</span>
      </div>
      <div className="sidebar-scroll" ref={scrollRef}>
        <div
          className="image-set-list"
          ref={listRef}
          role="listbox"
          aria-label="Images, in PDF order"
          style={{
            paddingTop: LIST_PAD_TOP + topSpacer,
            paddingBottom: LIST_PAD_BOTTOM + bottomSpacer,
          }}
        >
          {visibleMembers.map((tab, offset) => {
            const i = visibleStart + offset
            return (
              <div
                key={tab.id}
                data-tab={tab.id}
                data-index={i}
                role="option"
                aria-selected={tab.id === activeId}
                tabIndex={tab.id === activeId ? 0 : -1}
                title={tab.path && !tab.path.startsWith('browser:') ? tab.path : tab.title}
                className={[
                  'image-set-item',
                  tab.id === activeId ? 'active' : '',
                  drag?.id === tab.id ? 'dragging' : '',
                  drag && drag.to === i ? 'drop-before' : '',
                  drag && drag.to === members.length && i === members.length - 1 ? 'drop-after' : '',
                ].join(' ')}
                onClick={() => activate(tab.id)}
                onPointerDown={(e) => startDrag(e, tab.id, i)}
                onKeyDown={(e) => {
                  if (e.key === 'ArrowDown') step(i, 1)
                  else if (e.key === 'ArrowUp') step(i, -1)
                  else return
                  e.preventDefault()
                }}
              >
                <Thumb tab={tab} />
                <span className="image-set-name">
                  {tab.dirty && <span className="image-set-dirty" aria-label="Unsaved changes" />}
                  <span className="image-set-title">{tab.title}</span>
                </span>
                <button
                  type="button"
                  className="image-set-close"
                  aria-label={`Close ${tab.title}`}
                  title="Close this image"
                  onClick={(e) => {
                    e.stopPropagation()
                    void useWorkspace.getState().closeTab(tab.id)
                  }}
                >
                  <X size={12} />
                </button>
              </div>
            )
          })}
        </div>
      </div>
      <div className="sidebar-footer image-set-footer">
        <Button
          variant="primary"
          block
          disabled={exporting}
          title="One PDF with a page for each image, in this order"
          onClick={() => {
            setExporting(true)
            void exportImageSet(group).finally(() => setExporting(false))
          }}
        >
          <FileDown size={14} /> {exporting ? 'Exporting…' : 'Export as PDF…'}
        </Button>
      </div>
      <Resizer side="left" />
    </aside>
  )
}

/** How long after the last edit a thumbnail redraws: making a picture's bytes re-encodes all of it. */
const REDRAW_AFTER_EDIT_MS = 700
const THUMB_MAX_SIZE = 480
/**
 * Pictures with more pixels than this get a small decoded copy as their thumbnail; smaller ones
 * are shown as they are. An <img> keeps its picture decoded at full size while it's on screen, so
 * twelve 12 MP photos held about 500 MB in Chromium against about 60 MB as small copies. Up to
 * 1 MP the two hold about the same (61 against 49 MB for twelve 1280x800 screenshots), and the
 * <img> shows sooner because nothing is decoded and encoded again first.
 */
const THUMB_DECODE_PIXELS = 1_000_000

/** A GIF, or a WebP or PNG whose header says it's animated. */
function mayAnimate(bytes: Uint8Array, format: PictureFormat | null): boolean {
  if (format === 'gif') return true
  // An extended WebP (VP8X) has its animation flag in the byte after the chunk's size.
  if (format === 'webp') return bytes.length > 20 && String.fromCharCode(...bytes.subarray(12, 16)) === 'VP8X' && (bytes[20] & 0x02) !== 0
  if (format !== 'png') return false
  // An animated PNG has an acTL chunk before its first IDAT.
  for (let at = 8; at + 8 <= bytes.length; ) {
    const type = String.fromCharCode(...bytes.subarray(at + 4, at + 8))
    if (type === 'acTL') return true
    if (type === 'IDAT') return false
    at += 12 + (((bytes[at] << 24) | (bytes[at + 1] << 16) | (bytes[at + 2] << 8) | bytes[at + 3]) >>> 0)
  }
  return false
}

/**
 * A small JPEG (or PNG, with transparency) of a picture the web view can't show itself (HEIC,
 * TIFF, EMF/WMF) or of a big one (see THUMB_DECODE_PIXELS). Null if it can't be read at all.
 */
async function decodedPreview(bytes: Uint8Array, name: string): Promise<string | null> {
  try {
    const { decodePicture, isOpaque } = await import('../lib/images/decode')
    const small = await decodePicture(bytes, name, { maxSize: THUMB_MAX_SIZE })
    try {
      const mime = isOpaque(small) ? 'image/jpeg' : 'image/png'
      const blob = await new Promise<Blob | null>((resolve) => small.toBlob(resolve, mime, mime === 'image/jpeg' ? 0.85 : undefined))
      return blob && URL.createObjectURL(blob)
    } finally {
      small.width = small.height = 0
    }
  } catch {
    return null
  }
}

/** A picture's thumbnail, with the edits made to it (saved or not). */
const Thumb = memo(function Thumb({ tab }: { tab: DocTab }) {
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const [edits, setEdits] = useState(0)
  /** The bytes `url` shows, and whether a decoded preview of them was already tried. */
  const shown = useRef<{ bytes: Uint8Array; decoded: boolean } | null>(null)
  const mounted = useRef(true)

  useEffect(() => {
    mounted.current = true
    return () => {
      mounted.current = false
      shown.current = null
    }
  }, [])

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const stop = onEdited((id) => {
      if (id !== tab.id) return
      clearTimeout(timer)
      timer = setTimeout(() => setEdits((n) => n + 1), REDRAW_AFTER_EDIT_MS)
    })
    return () => {
      stop()
      clearTimeout(timer)
    }
  }, [tab.id])

  useEffect(() => {
    if (tab.deferred) {
      void ensureTabLoaded(tab.id)
      return
    }
    let cancelled = false
    // A picture that hasn't been shown yet has no editor, and no edits.
    const editor = getEditor(tab.id)
    void (async () => {
      const bytes = editor ? await editor.getBytes().catch(() => tab.bytes) : tab.bytes
      if (cancelled || !mounted.current || !bytes) return
      const name = tab.path ?? tab.title
      const format = pictureFormat(bytes, name)
      const dims = rasterDimensions(bytes, format)
      // An animation bigger than a thumbnail gets a still one, so it doesn't play in the sidebar.
      const big = mayAnimate(bytes, format) ? Math.max(dims?.width ?? 0, dims?.height ?? 0) > THUMB_MAX_SIZE : (dims?.width ?? 0) * (dims?.height ?? 0) > THUMB_DECODE_PIXELS
      if (dims && big) {
        const token = { bytes, decoded: true }
        shown.current = token
        const preview = await decodedPreview(bytes, name)
        if (!preview) return
        if (cancelled || !mounted.current || shown.current !== token) {
          URL.revokeObjectURL(preview)
          return
        }
        setFailed(false)
        setUrl(preview)
        return
      }
      shown.current = { bytes, decoded: false }
      // With its type, as a web view may not tell a HEIC from its bytes alone.
      const next = URL.createObjectURL(new Blob([bytes as BlobPart], format ? { type: PICTURE_MIME[format] } : {}))
      setFailed(false)
      setUrl(next)
    })()
    return () => {
      cancelled = true
      shown.current = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab.id, tab.loadId, tab.deferred, edits])

  // The last one goes when the next replaces it, or the picture closes.
  useEffect(() => () => void (url && URL.revokeObjectURL(url)), [url])

  const showDecoded = () => {
    setFailed(true)
    const now = shown.current
    if (!now || now.decoded) return
    now.decoded = true
    void decodedPreview(now.bytes, tab.path ?? tab.title).then((preview) => {
      if (!preview) return
      if (!mounted.current || shown.current !== now) {
        URL.revokeObjectURL(preview)
        return
      }
      setFailed(false)
      setUrl(preview)
    })
  }

  return (
    <span className="image-set-thumb">
      {url && !failed ? (
        <img src={url} alt="" draggable={false} decoding="async" onError={showDecoded} />
      ) : (
        <KindIcon kind="image" size={28} />
      )}
    </span>
  )
})
