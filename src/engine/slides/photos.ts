// Big photos on the slide being edited and in the slideshow, in Chromium. It keeps every photo it
// has shown in an `<img>` decoded at full size (42 MB for 4400 by 2475), up to 512 MB of them, even
// once the picture and its URL are gone. So these are shown on canvases, which are the app's to let
// go of. WebKit lets go of them by itself: it keeps the `<img>`, and only has the next slide's photos
// decoded ahead.
//
// To draw a photo smaller, Chromium halves it while it's still at least as big as it's shown, then
// scales that. The canvas holds the same halving, so the slide looks as it would with the `<img>`.
// A canvas takes two or three times its pixels, so only photos that show have one.

import { useLayoutEffect, type RefObject } from 'react'
import type { MediaCache } from '../paint'

/** A picture with fewer pixels than this stays an `<img>`: it takes 4 MB decoded. */
const MANY_PIXELS = 1024 * 1024
/** What's kept of photos that don't show just now. */
const MAX_BYTES = 64 * 1024 * 1024
/** Photos made at once. Each is decoded whole meanwhile. */
const AT_ONCE = 2
/** Only Chromium has it. */
const KEEPS_PHOTOS = typeof navigator !== 'undefined' && 'userAgentData' in navigator

interface Copy {
  bitmap: ImageBitmap
  /** What shows it, to show it at once when the slide is drawn again. A slide can have it twice, as a reflection does. */
  canvases: Set<HTMLCanvasElement>
}

interface Job {
  id: string
  blob: Blob
  /** How big the photo shows, in the screen's pixels. */
  width: number
  height: number
  wide: boolean
  /** What shows it. None yet for a slide that's next. */
  waiting: Set<HTMLElement>
  started?: boolean
}

const PICTURE = /<img src="(blob:[^"]+)"([^>]*?;width:([\d.]+)px;height:([\d.]+)px")/g

export class SlidePhotos {
  /** By media id, halvings and colors, the one used longest ago first. */
  private copies = new Map<string, Copy>()
  private jobs = new Map<string, Job>()
  private running = 0
  /** Photos' sizes as they show: a file's own can be on its side. */
  private sizes = new Map<string, { width: number; height: number }>()
  /** Pictures that have to be an `<img>`: moving ones, and ones brighter than a canvas shows. */
  private plain = new Set<string>()
  /** The copy each picture on a slide needs. */
  private wanted = new WeakMap<HTMLElement, string>()
  private disposed = false
  /** In WebKit, the photos of the slide that's likely to be next: it keeps them decoded while they're here. */
  private ahead: HTMLImageElement[] = []
  /** Screen pixels per slide pixel where the slide is edited. */
  editorPixels = 1

  constructor(private readonly media: MediaCache) {}

  /** A slide's HTML, with its big photos left for `fill`. */
  html(html: string): string {
    if (!KEEPS_PHOTOS || !html.includes('<img src="blob:')) return html
    return html.replace(PICTURE, (all, url: string, rest: string) => (this.big(url) ? `<img data-photo="${url}"${rest}` : all))
  }

  private big(url: string) {
    const from = this.media.source(url)
    if (!from?.width || !from.height || from.width * from.height < MANY_PIXELS) return null
    return /^image\/(jpeg|png)$/.test(from.blob.type) && !this.plain.has(from.id) ? from : null
  }

  /** The copy of a photo shown `w` by `h` screen pixels big: its name, and how to make it. */
  private need(url: string, w: number, h: number): { key: string; job: Job } | null {
    const from = this.big(url)
    if (!from) return null
    const { id, blob } = from
    const size = this.sizes.get(id) ?? { width: from.width!, height: from.height! }
    const [width, height] = [Math.ceil(w), Math.ceil(h)]
    const wide = matchMedia('(color-gamut: p3)').matches
    return { key: keyOf(id, halvings(size.width, size.height, width, height), wide), job: { id, blob, width, height, wide, waiting: new Set() } }
  }

  /**
   * Gives the photos in `root` (a slide drawn at `scale`) their canvases, now or once they're made.
   * One that shows already stays until the sharper one is there. Answers whether there are any.
   */
  fill(root: HTMLElement, scale: number): boolean {
    if (!KEEPS_PHOTOS || this.disposed) return false
    const photos = root.querySelectorAll<HTMLElement>('[data-photo]')
    const pixels = scale * (root.ownerDocument.defaultView?.devicePixelRatio || 1)
    if (!photos.length) {
      this.trim()
      return false
    }
    for (const el of photos) {
      const url = el.dataset.photo!
      const need = isTurned(el, root) ? null : this.need(url, parseFloat(el.style.width) * pixels, parseFloat(el.style.height) * pixels)
      if (!need) {
        showPlain(el)
        continue
      }
      const { key, job } = need
      if (this.wanted.get(el) === key) continue
      this.wanted.set(el, key)
      const hit = this.copies.get(key)
      if (hit) this.place(el, key, hit)
      else this.ask(key, job).waiting.add(el)
    }
    this.trim()
    this.start()
    return true
  }

  /** Makes the photos of a slide that's likely to be next, from its HTML, for `pixels` screen pixels per slide pixel. */
  prepare(html: string, pixels: number) {
    if (this.disposed) return
    if (!KEEPS_PHOTOS) {
      this.decodeAhead(html)
      return
    }
    // Only the last slide asked for is likely still.
    for (const [key, job] of this.jobs) if (!job.started && !job.waiting.size) this.jobs.delete(key)
    for (const [, url, , w, h] of html.matchAll(PICTURE)) {
      const need = this.need(url, Number(w) * pixels, Number(h) * pixels)
      if (need && !this.use(need.key)) this.ask(need.key, need.job)
    }
    this.start()
  }

  private decodeAhead(html: string) {
    const urls = [...html.matchAll(PICTURE)].map(([, url]) => url)
    const big = [...new Set(urls)].filter((url) => {
      const { width = 0, height = 0 } = this.media.source(url) ?? {}
      return width * height >= MANY_PIXELS
    })
    if (big.join() === this.ahead.map((img) => img.src).join()) return
    this.ahead = big.map((url) => {
      const img = new Image()
      img.src = url
      void img.decode().catch(() => {})
      return img
    })
  }

  private ask(key: string, job: Job): Job {
    const known = this.jobs.get(key) ?? job
    this.jobs.set(key, known)
    return known
  }

  /** The copy `key`, noted as used last. */
  private use(key: string): Copy | undefined {
    const hit = this.copies.get(key)
    if (hit) {
      this.copies.delete(key)
      this.copies.set(key, hit)
    }
    return hit
  }

  private place(el: HTMLElement, key: string, copy: Copy) {
    this.use(key)
    const doc = el.ownerDocument
    // The slide before can still show it, in a transition or another window.
    let canvas = [...copy.canvases].find((c) => !c.isConnected && c.ownerDocument === doc)
    if (!canvas) {
      canvas = doc.createElement('canvas')
      draw(canvas, copy.bitmap, copy.bitmap.width, copy.bitmap.height, key.endsWith('w'))
      copy.canvases.add(canvas)
    }
    canvas.style.cssText = el.style.cssText
    canvas.dataset.photo = el.dataset.photo
    this.wanted.set(canvas, key)
    el.replaceWith(canvas)
  }

  private start() {
    while (this.running < AT_ONCE) {
      const waiting = [...this.jobs].filter(([, job]) => !job.started)
      const next = waiting.find(([, job]) => job.waiting.size) ?? (this.running ? undefined : waiting[0])
      if (!next) return
      next[1].started = true
      this.running++
      void this.make(...next).finally(() => {
        this.running--
        this.jobs.delete(next[0])
        if (!this.disposed) this.start()
      })
    }
  }

  private async make(asked: string, job: Job) {
    const { id, blob, width, height, wide, waiting } = job
    const shown = () => [...waiting].filter((el) => el.isConnected && this.wanted.get(el) === asked)
    // Left before it was its turn.
    if (waiting.size && !shown().length) return
    const made = await halve(blob, width, height, wide).catch(() => null)
    if (this.disposed || !made) {
      made?.bitmap.close()
      this.plain.add(id)
      if (!this.disposed) for (const el of shown()) showPlain(el)
      return
    }
    this.sizes.set(id, { width: made.width, height: made.height })
    const key = keyOf(id, halvings(made.width, made.height, width, height), wide)
    const known = this.copies.get(key)
    const copy: Copy = { bitmap: made.bitmap, canvases: known?.canvases ?? new Set() }
    known?.bitmap.close()
    this.copies.set(key, copy)
    for (const el of shown()) this.place(el, key, copy)
    // The newest stays, however big it is.
    this.trim(Math.max(MAX_BYTES, bytesOf(copy)))
  }

  /** Lets go of canvases that don't show now, and of the photos shown longest ago down to `bytes`. */
  trim(bytes = MAX_BYTES) {
    if (!bytes) this.ahead = []
    let held = 0
    const spare = [...this.copies].filter(([, copy]) => {
      release(copy)
      if (!copy.canvases.size) held += bytesOf(copy)
      return !copy.canvases.size
    })
    for (const [key, copy] of spare) {
      if (held <= bytes) break
      this.copies.delete(key)
      held -= bytesOf(copy)
      copy.bitmap.close()
    }
  }

  dispose() {
    this.disposed = true
    this.ahead = []
    for (const copy of this.copies.values()) {
      release(copy, true)
      copy.bitmap.close()
    }
    this.copies.clear()
    this.jobs.clear()
    this.sizes.clear()
    this.plain.clear()
  }
}

const keyOf = (id: string, halved: number, wide: boolean) => `${id}/${halved}${wide ? 'w' : ''}`

const bytesOf = ({ bitmap }: Copy) => bitmap.width * bitmap.height * 4

/** A copy's canvases that don't show go, their pixels at once and not with the next garbage collection. */
function release(copy: Copy, all = false) {
  for (const canvas of copy.canvases) {
    if (canvas.isConnected && !all) continue
    canvas.width = canvas.height = 0
    copy.canvases.delete(canvas)
  }
}

/** Draws in main memory: a canvas on the graphics card would be a layer of its own on the page. */
function draw(canvas: HTMLCanvasElement | OffscreenCanvas, from: ImageBitmap, width: number, height: number, wide: boolean) {
  canvas.width = width
  canvas.height = height
  const settings: CanvasRenderingContext2DSettings = { willReadFrequently: true, colorSpace: wide ? 'display-p3' : 'srgb' }
  const ctx = canvas.getContext('2d', settings) as CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D
  // Halving, each pixel is the mean of the four it stands for.
  ctx.imageSmoothingQuality = 'low'
  ctx.globalCompositeOperation = 'copy'
  ctx.drawImage(from, 0, 0, width, height)
}

/** How often a `width` by `height` picture can be halved and still be at least `w` by `h`. */
function halvings(width: number, height: number, w: number, h: number): number {
  let n = 0
  while (width >> (n + 1) >= Math.max(1, w) && height >> (n + 1) >= Math.max(1, h)) n++
  return n
}

/** Whether a picture is a PNG or JPEG that a canvas shows as an `<img>` does: it doesn't move, and isn't in HDR. */
async function fitsCanvas(blob: Blob): Promise<boolean> {
  const head = new Uint8Array(await blob.slice(0, 256 * 1024).arrayBuffer())
  if (head[0] === 0xff && head[1] === 0xd8) return !/hdrgm:Version|urn:iso:std:iso:ts:21496/.test(new TextDecoder('latin1').decode(head))
  if (head[0] !== 0x89 || head[1] !== 0x50) return false
  const view = new DataView(head.buffer)
  for (let at = 8; at + 8 <= head.length; at += view.getUint32(at) + 12) {
    const name = String.fromCharCode(...head.subarray(at + 4, at + 8))
    if (name === 'acTL' || name === 'cICP') return false
    if (name === 'IDAT') break
  }
  return true
}

/**
 * A photo halved while it stays at least `w` by `h`, with its whole size the way up it shows, or
 * null when it has to be an `<img>`. Chromium decodes it away from the page's thread.
 */
async function halve(blob: Blob, w: number, h: number, wide: boolean): Promise<{ bitmap: ImageBitmap; width: number; height: number } | null> {
  const [fits, whole] = await Promise.all([fitsCanvas(blob), createImageBitmap(blob)])
  if (!fits) {
    whole.close()
    return null
  }
  const { width, height } = whole
  let bitmap = whole
  for (let n = 1; n <= halvings(width, height, w, h); n++) {
    const canvas = new OffscreenCanvas(1, 1)
    draw(canvas, bitmap, width >> n, height >> n, wide)
    bitmap.close()
    bitmap = canvas.transferToImageBitmap()
  }
  return { bitmap, width, height }
}

/** Chromium draws a picture at an angle from all its pixels, which a canvas would show softer. */
function isTurned(el: HTMLElement, root: HTMLElement): boolean {
  for (let at = el.parentElement; at && at !== root; at = at.parentElement) {
    const turn = /rotate\((-?[\d.]+)deg/.exec(at.style.transform)
    if (turn && Number(turn[1]) % 90 !== 0) return true
    // A reflection is only upside down, and no bigger.
    const [a, b, c, d] = /matrix\(([^)]*)\)/.exec(at.style.transform)?.[1].split(',').map((v) => Math.abs(Number(v))) ?? [1, 0, 0, 1]
    if (b > 0.001 || c > 0.001 || a > 1.001 || d > 1.001) return true
  }
  return false
}

/** Shows the photo itself. */
function showPlain(el: HTMLElement) {
  const img = el instanceof HTMLImageElement || el.tagName === 'IMG' ? (el as HTMLImageElement) : el.ownerDocument.createElement('img')
  const url = el.dataset.photo!
  img.removeAttribute('data-photo')
  img.alt = ''
  img.draggable = false
  img.src = url
  if (img !== el) {
    img.style.cssText = el.style.cssText
    el.replaceWith(img)
  }
}

/** Fills the photos of the slide drawn at `scale` in `ref`, again when it or the screen's density changes. */
export function usePhotos(photos: SlidePhotos, ref: RefObject<HTMLElement | null>, html: string | undefined, scale: number, on = true) {
  useLayoutEffect(() => {
    const root = ref.current
    if (!on || !root || html === undefined) return
    const win = root.ownerDocument.defaultView ?? window
    let density: MediaQueryList | undefined
    const fill = () => {
      density?.removeEventListener('change', fill)
      density = undefined
      if (!photos.fill(root, scale)) return
      density = win.matchMedia(`(resolution: ${win.devicePixelRatio}dppx)`)
      density.addEventListener('change', fill)
    }
    fill()
    return () => density?.removeEventListener('change', fill)
  }, [photos, ref, html, scale, on])
}
