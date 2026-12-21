// A read-only PDF view a plugin can put in its own element (context.createPdfView), drawn by
// the same PDFium engine and viewer as PDF tabs. Showing a new PDF keeps the place and zoom, so
// a live preview (LaTeX) doesn't jump while you type. Home's preview of the file is drawn from
// the PDF on show, so it costs no second engine.

import { forwardRef, useCallback, useImperativeHandle, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { PdfEngine } from '../editors/pdf/engine/client'
import type { PageInfo } from '../editors/pdf/engine/protocol'
import { DocStore } from '../editors/pdf/engine/store'
import type { PageSlot, ViewerHandle } from '../editors/pdf/viewer/Viewer'
import { Viewer } from '../editors/pdf/viewer/Viewer'
import { TextLayer } from '../editors/pdf/viewer/layers'
import { useTextSelection } from '../editors/pdf/text/useTextSelection'
import '../editors/pdf/pdf.css'
import type { PdfView } from './api'
import type { PdfPoint } from './synctex'

/** The host's view: what plugins get, and Home's preview of the PDF on show, which they don't. */
export interface HostPdfView extends PdfView {
  reveal(point: PdfPoint): void
  firstPage(): Promise<HTMLCanvasElement | null>
}

const Preview = forwardRef<HostPdfView, { onPoint?: (point: PdfPoint) => void }>(function Preview({ onPoint }, ref) {
  const [store, setStore] = useState<DocStore | null>(null)
  const [pages, setPages] = useState<PageInfo[]>([])
  const storeRef = useRef<DocStore | null>(null)
  const starting = useRef<Promise<DocStore> | null>(null)
  const viewer = useRef<ViewerHandle>(null)
  const destroyed = useRef(false)
  const [mark, setMark] = useState<PdfPoint | null>(null)
  const clearMark = useRef(0)
  const click = useRef(0)

  useImperativeHandle(ref, () => ({
    async show(bytes) {
      if (destroyed.current) return
      window.clearTimeout(click.current)
      setMark(null)
      starting.current ??= PdfEngine.create().then((engine) => {
        const s = new DocStore(engine)
        s.subscribe(() => setPages(s.pages))
        storeRef.current = s
        return s
      })
      const s = await starting.current
      if (destroyed.current) return
      const result = await s.engine.call('open', [bytes.slice().buffer, ''])
      if (destroyed.current) return
      s.replaced(result.pages)
      setStore(s)
    },
    zoom(direction) {
      if (direction === 'reset') viewer.current?.setZoom('auto')
      else viewer.current?.step(direction === 'in' ? 1 : -1)
    },
    reveal(point) {
      viewer.current?.reveal(point.page - 1, { x: point.x, y: point.y, w: 1, h: 1 })
      setMark(point)
      window.clearTimeout(clearMark.current)
      clearMark.current = window.setTimeout(() => setMark(null), 2000)
    },
    async firstPage() {
      const s = storeRef.current
      if (!s || destroyed.current) return null
      return (await import('../lib/previews/draw')).pdfPreview(s)
    },
    destroy() {
      destroyed.current = true
      window.clearTimeout(click.current)
      window.clearTimeout(clearMark.current)
      // The store may still be starting; destroy it once it exists.
      void starting.current?.then((s) => s.destroy())
    },
  }))

  const noop = useCallback(() => {}, [])
  const selection = useTextSelection(store, viewer)
  // Keyed by the page's revision: a new PDF can reuse a page's key, and its text must be read again.
  const renderPage = useCallback(
    ({ index, page, unit }: PageSlot) => (
      <>
        {storeRef.current && selection && <TextLayer key={storeRef.current.rev(page.key)} store={storeRef.current} index={index} page={page} selection={selection} />}
        {mark?.page === index + 1 && <span className="pdf-sync-point" style={{ left: mark.x * unit, top: mark.y * unit }} />}
      </>
    ),
    [selection, mark],
  )

  return (
    <div
      className="pdf-stage tool-select pdf-preview"
      onMouseDown={() => window.clearTimeout(click.current)}
      onClick={(e) => {
        if (!onPoint || e.detail !== 1 || e.shiftKey || e.metaKey || e.altKey || e.ctrlKey || !selection?.empty) return
        const hit = viewer.current?.hitTest(e.clientX, e.clientY)
        // Leave a double-click or a drag to the PDF text selection.
        if (hit) click.current = window.setTimeout(() => onPoint({ page: hit.index + 1, x: hit.x, y: hit.y }), 300)
      }}
    >
      {store && <Viewer ref={viewer} store={store} pages={pages} awake rebuilt onPageChange={noop} onZoomChange={noop} renderPage={renderPage} />}
    </div>
  )
})

export function createPdfView(element: HTMLElement, onPoint?: (point: PdfPoint) => void): HostPdfView {
  const root = createRoot(element)
  let handle: HostPdfView | null = null
  const ready = new Promise<HostPdfView>((resolve) => {
    root.render(
      <Preview
        onPoint={onPoint}
        ref={(h) => {
          handle = h
          if (h) resolve(h)
        }}
      />,
    )
  })
  let closed = false
  return {
    show: async (bytes) => {
      if (!closed) await (await ready).show(bytes)
    },
    reveal: (point) => handle?.reveal(point),
    zoom: (direction) => handle?.zoom(direction),
    firstPage: async () => (closed ? null : (await ready).firstPage()),
    destroy: () => {
      if (closed) return
      closed = true
      handle?.destroy()
      // Unmounting while the plugin's own React renders would warn; let that finish first.
      queueMicrotask(() => root.unmount())
    },
  }
}
