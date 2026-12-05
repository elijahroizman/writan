// The sidebar of pictures opened together (see `group` in state/workspace.ts): each one's
// thumbnail, in the order Export as PDF puts them. Click one to bring it to the front, drag one to
// move it, and Export as PDF makes a PDF with a page for each.

import './image-set.css'
import { FileDown, X } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import type { DocTab } from '../state/workspace'
import { ensureTabLoaded, getEditor, onEdited, useWorkspace } from '../state/workspace'
import { exportImageSet } from '../lib/imageSet'
import { PICTURE_MIME, pictureFormat } from '../lib/images/formats'
import { Button, DocBadge, KindIcon } from './ui'
import { Resizer } from './Workbench'

export function ImageSetSidebar({ group, members, activeId }: { group: string; members: DocTab[]; activeId: string }) {
  const listRef = useRef<HTMLDivElement>(null)
  const [drag, setDrag] = useState<{ id: string; to: number } | null>(null)
  const [exporting, setExporting] = useState(false)

  // The picture in front stays in view, as when ↑ and ↓ step through them.
  useEffect(() => {
    listRef.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(activeId)}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [activeId])

  const activate = (id: string) => useWorkspace.getState().activate(id)

  /** Where a drop at `y` goes: before the picture whose middle is below it. */
  const targetAt = (y: number) => {
    const items = [...listRef.current!.querySelectorAll<HTMLElement>('.image-set-item')]
    const i = items.findIndex((el) => {
      const r = el.getBoundingClientRect()
      return y < r.top + r.height / 2
    })
    return i === -1 ? items.length : i
  }

  const startDrag = (e: React.PointerEvent, id: string, index: number) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest('.image-set-close')) return
    const startY = e.clientY
    const scroller = listRef.current!.closest('.sidebar-scroll')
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
    listRef.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(next.id)}"]`)?.focus()
  }

  return (
    <aside className="pane left image-set-pane" aria-label="Images">
      <div className="sidebar-header">
        <DocBadge kind="image" />
        <span className="title">{members.length === 1 ? '1 image' : `${members.length} images`}</span>
      </div>
      <div className="sidebar-scroll">
        <div className="image-set-list" ref={listRef} role="listbox" aria-label="Images, in PDF order">
          {members.map((tab, i) => (
            <div
              key={tab.id}
              data-tab={tab.id}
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
          ))}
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
        <span className="image-set-hint">Drag an image to change its place in the PDF.</span>
      </div>
      <Resizer side="left" />
    </aside>
  )
}

/** How long after the last edit a thumbnail redraws: making a picture's bytes re-encodes all of it. */
const REDRAW_AFTER_EDIT_MS = 700

/**
 * A small JPEG of a picture the web view can't show itself: HEIC, outside Safari. Null if it
 * can't be read at all.
 */
async function decodedPreview(bytes: Uint8Array, name: string): Promise<string | null> {
  try {
    const { decodePicture } = await import('../lib/images/decode')
    const full = await decodePicture(bytes, name)
    const { width, height } = full
    const scale = Math.min(1, 480 / Math.max(width, height))
    const small = document.createElement('canvas')
    small.width = Math.max(1, Math.round(width * scale))
    small.height = Math.max(1, Math.round(height * scale))
    small.getContext('2d')!.drawImage(full, 0, 0, small.width, small.height)
    full.width = full.height = 0
    const blob = await new Promise<Blob | null>((resolve) => small.toBlob(resolve, 'image/jpeg', 0.85))
    return blob && URL.createObjectURL(blob)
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
      if (cancelled || !bytes) return
      shown.current = { bytes, decoded: false }
      // With its type, as a web view may not tell a HEIC from its bytes alone.
      const format = pictureFormat(bytes, tab.path ?? tab.title)
      const next = URL.createObjectURL(new Blob([bytes as BlobPart], format ? { type: PICTURE_MIME[format] } : {}))
      setFailed(false)
      setUrl(next)
    })()
    return () => {
      cancelled = true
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
      if (shown.current !== now) return URL.revokeObjectURL(preview)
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
