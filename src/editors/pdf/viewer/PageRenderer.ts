// Draws one page: a whole-page canvas (capped in size) plus sharp tiles for the part on screen
// when zoomed in past what the cap allows. Old drawings stay up, stretched, until new ones
// arrive, so zooming and rotating never flash blank. Until a page's first drawing arrives, its
// thumbnail stands in when there is one, so a page scrolled to quickly isn't blank.

import { discardBitmap, isCancelled, Priority } from '../engine/client'
import type { Api, Bitmap, Box, PageInfo } from '../engine/protocol'
import type { DocStore } from '../engine/store'
import type { DarkPage } from '../../../engine/pageColorMap'
import { yieldToMain } from '../../../lib/images/mediaClient'
import { devicePixelRatioCapped, drawBitmap } from '../engine/store'

/** Biggest whole-page bitmap, in pixels (about 16 MB). */
const MAX_BASE_PIXELS = 4_200_000
/** Tile edge in device pixels. */
const TILE = 1024
/** Extra CSS pixels around the window to have tiles ready for. */
const TILE_MARGIN = 200

export interface RenderParams {
  page: PageInfo
  rev: number
  /** Drawn for a dark page in these colors (engine/pageColors.ts), or in its real colors. */
  dark: (DarkPage & { key: string }) | null
  /** CSS pixels per point. */
  unit: number
  priority: number
}

interface Tile {
  canvas: HTMLCanvasElement
  /** Area covered, in points. */
  rect: Box
}

export class PageRenderer {
  private base: HTMLCanvasElement | null = null
  private baseRotation = 0
  private basePhoto = false
  private baseSig = ''
  private contentSig = ''
  private baseJob: AbortController | null = null
  private tiles = new Map<string, Tile>()
  private tileJobs = new Map<string, AbortController>()
  private params: RenderParams | null = null
  /** The part of the page on screen, in page CSS pixels. */
  private visibleRect: Box | null = null
  private tileTimer = 0
  private zoomFrame = 0
  private destroyed = false
  /** The thumbnail shown until the first drawing arrives. */
  private placeholder: HTMLImageElement | null = null
  private failure: HTMLElement | null = null
  private stopWatchingThumb: (() => void) | null = null

  constructor(
    private host: HTMLElement,
    private pageEl: HTMLElement,
    private store: DocStore,
  ) {}

  update(params: RenderParams) {
    const zoomed = this.params !== null && this.params.unit !== params.unit
    this.params = params
    const { page, rev, dark, unit, priority } = params
    const dpr = devicePixelRatioCapped()
    const full = unit * dpr
    const baseScale = Math.min(full, Math.sqrt(MAX_BASE_PIXELS / (page.width * page.height)))
    const contentSig = `${page.key}:${page.rotation}:${rev}:${dark?.key ?? ''}`
    const sig = `${contentSig}:${baseScale.toFixed(5)}`
    if (sig !== this.baseSig) {
      if (this.base && page.rotation !== this.baseRotation) this.rotateStale(page.rotation - this.baseRotation, page)
      if (contentSig.split(':')[1] !== this.contentSig.split(':')[1]) this.dropTiles(() => true)
      // A missed revision, pending draw or different view needs a complete bitmap.
      const previous = `${page.key}:0:${rev - 1}::${baseScale.toFixed(5)}`
      // An answer only changes its field's place on the page: that's drawn over the picture there is.
      const boxes = this.base && !this.basePhoto && this.pageEl.dataset.loaded === 'true' && this.baseSig === `${page.key}:${page.rotation}:${rev - 1}:${dark?.key ?? ''}:${baseScale.toFixed(5)}`
        ? this.store.changedBoxes(page.key, rev) : undefined
      const highlight = this.base && !this.basePhoto && !dark && page.rotation === 0 && this.baseSig === previous && this.pageEl.dataset.loaded === 'true'
        && this.base.width === Math.round(page.width * baseScale) && this.base.height === Math.round(page.height * baseScale)
        ? this.store.addedHighlight(page.key, rev) : undefined
      this.baseSig = sig
      this.contentSig = contentSig
      this.baseJob?.abort()
      const job = new AbortController()
      this.baseJob = job
      this.pageEl.dataset.loaded = 'false'
      if (!this.base) this.standIn(page)
      const colors = dark && { page: dark.page, ink: dark.ink }
      const drawing = boxes
        ? this.drawBoxes(page, boxes, colors, priority, job.signal)
        : this.store.engine.call('render', [page.key, baseScale, null, colors, highlight, this.store.layers], { priority, signal: job.signal }).then((bitmap) => {
            if (job.signal.aborted || this.destroyed) return discardBitmap(bitmap)
            if (highlight && this.base) drawBitmap(this.base, bitmap)
            else this.showBase(bitmap, page.rotation)
            this.basePhoto = !!bitmap.photo
          })
      drawing
        .then(() => {
          if (job.signal.aborted || this.destroyed) return
          this.pageEl.dataset.loaded = 'true'
          this.pageEl.dispatchEvent(new CustomEvent('pagerendered', { bubbles: true, detail: { key: page.key, rev } }))
          if (this.params && this.wantedTiles().size === 0) this.dropTiles(() => true)
          if (this.store.hasThumbSubscribers()) void this.offerThumb(page, dark?.key ?? '')
        })
        .catch((err) => {
          if (isCancelled(err)) return
          console.warn(err)
          if (!job.signal.aborted && !this.destroyed && !this.base) this.showFailure()
        })
    }
    this.scheduleTiles(zoomed)
  }

  /** Where the window is, relative to this page (CSS pixels). */
  setVisibleRect(rect: Box | null) {
    this.visibleRect = rect
    this.placeFailure()
    this.scheduleTiles()
  }

  /** Draws parts of the page (display points) over the picture of it, exactly as they are in a drawing of the whole page. */
  private async drawBoxes(page: PageInfo, boxes: Box[], colors: Parameters<Api['render']>[3], priority: number, signal: AbortSignal) {
    const { width, height } = this.base!
    const [sx, sy] = [width / page.width, height / page.height]
    const parts = await Promise.all(
      boxes.map(async ({ x, y, w, h }) => {
        // Whole pixels, so its edges fall where they did, with a little around it for a border.
        const [left, top] = [Math.max(0, Math.floor(x * sx) - 2), Math.max(0, Math.floor(y * sy) - 2)]
        const [right, bottom] = [Math.min(width, Math.ceil((x + w) * sx) + 2), Math.min(height, Math.ceil((y + h) * sy) + 2)]
        if (right <= left || bottom <= top) return null
        const rect = { x: left / sx, y: top / sy, w: (right - left) / sx, h: (bottom - top) / sy }
        return { left, top, bitmap: await this.store.engine.call('render', [page.key, sx, rect, colors, null, this.store.layers], { priority, signal }) }
      }),
    )
    for (const part of parts) {
      if (!part) continue
      if (signal.aborted || !this.base) discardBitmap(part.bitmap)
      else drawBitmap(this.base, part.bitmap, part.left, part.top)
    }
  }

  /** Makes the page's thumbnail from its drawing, after the browser has had a chance to show it. */
  private async offerThumb(page: PageInfo, colors: string) {
    const base = this.base
    const rev = this.store.rev(page.key)
    await yieldToMain()
    // Released, or out of date: the page's next drawing offers its own.
    if (this.destroyed || !base || this.base !== base || this.store.rev(page.key) !== rev) return
    const index = this.store.pages.findIndex((p) => p.key === page.key)
    if (index !== -1 && this.store.pages[index].rotation === page.rotation) await this.store.offerThumb(index, base, colors)
  }

  /** Say so on a page that couldn't be drawn (one picture can need more memory than PDFium has), so it doesn't pass for an empty one. */
  private showFailure() {
    if (this.failure) return
    this.failure = document.createElement('p')
    this.failure.className = 'page-failure'
    this.failure.setAttribute('role', 'status')
    this.failure.textContent = 'Writan couldn’t draw this page. It’s still in the file.'
    this.host.prepend(this.failure)
    this.placeFailure()
  }

  /** In the middle of what's on screen: a page this hard to draw is often wider than the window. */
  private placeFailure() {
    const rect = this.visibleRect
    if (!this.failure || !rect) return
    const { clientWidth, clientHeight } = this.host
    const left = Math.max(0, rect.x)
    const top = Math.max(0, rect.y)
    const right = Math.min(clientWidth, rect.x + rect.w)
    const bottom = Math.min(clientHeight, rect.y + rect.h)
    if (right <= left || bottom <= top) return
    this.failure.style.inset = `${top}px ${clientWidth - right}px ${clientHeight - bottom}px ${left}px`
  }

  private dropFailure() {
    this.failure?.remove()
    this.failure = null
  }

  private showBase(bitmap: Bitmap, rotation: number) {
    this.dropFailure()
    const canvas = document.createElement('canvas')
    canvas.className = 'page-base'
    canvas.width = bitmap.width
    canvas.height = bitmap.height
    drawBitmap(canvas, bitmap)
    this.host.prepend(canvas)
    if (this.base) release(this.base)
    this.base = canvas
    this.baseRotation = rotation
    this.dropStandIn()
  }

  /**
   * Show the page's thumbnail, stretched, until it's drawn: a photo or scan can take a moment to
   * draw. One that arrives while waiting is shown then.
   */
  private standIn(page: PageInfo) {
    const show = () => {
      if (this.base || this.destroyed) return
      const index = this.store.pages.findIndex((p) => p.key === page.key)
      const thumb = index === -1 ? undefined : this.store.thumb(index)
      // Only a thumbnail of the page as it is now: one from before a turn or an edit goes.
      if (!thumb || thumb.rotation !== this.params?.page.rotation || thumb.rev !== this.store.rev(page.key) || thumb.colors !== (this.params?.dark?.key ?? '')) {
        this.placeholder?.remove()
        this.placeholder = null
        return
      }
      if (!this.placeholder) {
        this.placeholder = document.createElement('img')
        this.placeholder.className = 'page-placeholder'
        this.placeholder.alt = ''
        this.placeholder.draggable = false
        this.host.prepend(this.placeholder)
      }
      if (this.placeholder.src !== thumb.url) this.placeholder.src = thumb.url
    }
    show()
    this.stopWatchingThumb ??= this.store.subscribeThumb(page.key, show, false)
  }

  private dropStandIn() {
    this.stopWatchingThumb?.()
    this.stopWatchingThumb = null
    this.placeholder?.remove()
    this.placeholder = null
  }

  /** While a rotated page redraws, turn the old drawing so it already looks right. */
  private rotateStale(quarterTurns: number, page: PageInfo) {
    const base = this.base!
    const turns = ((quarterTurns % 4) + 4) % 4
    if (turns % 2 === 1) {
      base.style.width = `${(page.height / page.width) * 100}%`
      base.style.height = `${(page.width / page.height) * 100}%`
    } else {
      base.style.width = base.style.height = ''
    }
    base.style.left = base.style.top = '50%'
    base.style.transform = `translate(-50%, -50%) rotate(${turns * 90}deg)`
  }

  private scheduleTiles(zoomed = false) {
    window.clearTimeout(this.tileTimer)
    // A pinch has already finished when the zoom changes. Use the new viewport after layout
    // without waiting for the scroll debounce, even if anchoring the zoom fires a scroll event.
    if (zoomed) {
      cancelAnimationFrame(this.zoomFrame)
      this.zoomFrame = requestAnimationFrame(() => {
        this.zoomFrame = 0
        this.updateTiles()
      })
    } else if (!this.zoomFrame) {
      this.tileTimer = window.setTimeout(() => this.updateTiles(), 50)
    }
  }

  /** Tile ids that should be on screen now, with the page rectangle (points) each covers. */
  private wantedTiles(): Map<string, Box> {
    const wanted = new Map<string, Box>()
    const p = this.params
    const vis = this.visibleRect
    if (!p || !vis) return wanted
    const { page, unit } = p
    const dpr = devicePixelRatioCapped()
    const full = unit * dpr
    const baseScale = Math.min(full, Math.sqrt(MAX_BASE_PIXELS / (page.width * page.height)))
    if (full <= baseScale * 1.1) return wanted
    const W = Math.round(page.width * full)
    const H = Math.round(page.height * full)
    const x0 = Math.max(0, (vis.x - TILE_MARGIN) * dpr)
    const y0 = Math.max(0, (vis.y - TILE_MARGIN) * dpr)
    const x1 = Math.min(W, (vis.x + vis.w + TILE_MARGIN) * dpr)
    const y1 = Math.min(H, (vis.y + vis.h + TILE_MARGIN) * dpr)
    if (x1 <= x0 || y1 <= y0) return wanted
    const scale = W / page.width
    for (let ty = Math.floor(y0 / TILE); ty * TILE < y1; ty++) {
      for (let tx = Math.floor(x0 / TILE); tx * TILE < x1; tx++) {
        const w = Math.min(TILE, W - tx * TILE)
        const h = Math.min(TILE, H - ty * TILE)
        wanted.set(`${this.contentSig}:${W}:${tx}:${ty}`, { x: (tx * TILE) / scale, y: (ty * TILE) / scale, w: w / scale, h: h / scale })
      }
    }
    return wanted
  }

  private updateTiles() {
    if (this.destroyed || !this.params) return
    const wanted = this.wantedTiles()
    for (const [id, job] of this.tileJobs) {
      if (!wanted.has(id)) {
        job.abort()
        this.tileJobs.delete(id)
      }
    }
    if (!wanted.size) {
      // Nothing to sharpen: the whole-page drawing is enough (old tiles go once it's redrawn).
      if (this.pageEl.dataset.loaded === 'true') this.dropTiles(() => true)
      return
    }
    const { page, unit, dark } = this.params
    const dpr = devicePixelRatioCapped()
    const W = Math.round(page.width * unit * dpr)
    const scale = W / page.width
    const vis = this.visibleRect!
    const cx = (vis.x + vis.w / 2) / unit
    const cy = (vis.y + vis.h / 2) / unit
    for (const [id, rect] of wanted) {
      if (this.tiles.has(id) || this.tileJobs.has(id)) continue
      const job = new AbortController()
      this.tileJobs.set(id, job)
      const distance = Math.hypot(rect.x + rect.w / 2 - cx, rect.y + rect.h / 2 - cy) / Math.max(page.width, page.height)
      this.store.engine
        .call('render', [page.key, scale, rect, dark && { page: dark.page, ink: dark.ink }, null, this.store.layers], { priority: Priority.tiles + distance, signal: job.signal })
        .then((bitmap) => {
          this.tileJobs.delete(id)
          if (job.signal.aborted || this.destroyed) return discardBitmap(bitmap)
          const canvas = document.createElement('canvas')
          canvas.className = 'page-tile'
          canvas.width = bitmap.width
          canvas.height = bitmap.height
          drawBitmap(canvas, bitmap)
          canvas.style.left = `${(rect.x / page.width) * 100}%`
          canvas.style.top = `${(rect.y / page.height) * 100}%`
          canvas.style.width = `${(rect.w / page.width) * 100}%`
          canvas.style.height = `${(rect.h / page.height) * 100}%`
          this.host.append(canvas)
          this.tiles.set(id, { canvas, rect })
          // Once everything on screen is sharp at the new zoom, drop leftovers from the old one.
          const now = this.wantedTiles()
          if ([...now.keys()].every((k) => this.tiles.has(k))) this.dropTiles((t) => !now.has(t))
        })
        .catch((err) => {
          this.tileJobs.delete(id)
          if (!isCancelled(err)) console.warn(err)
        })
    }
    // Tiles (of any zoom) well off screen go right away.
    const m = TILE_MARGIN * 2
    const area = { x: (vis.x - m) / unit, y: (vis.y - m) / unit, w: (vis.w + 2 * m) / unit, h: (vis.h + 2 * m) / unit }
    this.dropTiles((id, tile) => !wanted.has(id) && !intersects(tile.rect, area))
  }

  private dropTiles(which: (id: string, tile: Tile) => boolean) {
    for (const [id, tile] of this.tiles) {
      if (!which(id, tile)) continue
      release(tile.canvas)
      this.tiles.delete(id)
    }
  }

  destroy() {
    this.destroyed = true
    window.clearTimeout(this.tileTimer)
    cancelAnimationFrame(this.zoomFrame)
    this.baseJob?.abort()
    for (const job of this.tileJobs.values()) job.abort()
    this.tileJobs.clear()
    this.dropTiles(() => true)
    this.dropStandIn()
    this.dropFailure()
    if (this.base) release(this.base)
    this.base = null
  }
}

const intersects = (a: Box, b: Box) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h

/** Remove a canvas and free its pixels now (WebKit otherwise holds them until GC). */
function release(canvas: HTMLCanvasElement) {
  canvas.remove()
  canvas.width = canvas.height = 0
}
