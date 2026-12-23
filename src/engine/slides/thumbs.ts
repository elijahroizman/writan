// Small copies of a deck's pictures, for its thumbnails. The web view decodes a picture whole
// however small it's drawn (a 4400 by 2475 photo takes 42 MB), and keeps a drawing converted from a
// Windows metafile as thousands of elements. A thumbnail of a slide with one shows a copy near the
// size it's drawn instead. Pictures that cost little are shown as they are.

import type { MediaCache } from '../paint'
import { drawPicture, encodeCanvas, isOpaque } from '../../lib/images/decode'
import { callMediaWorker } from '../../lib/images/mediaClient'

/** Copies come in these sizes (the longer side, in pixels), so a small change of width reuses one. */
const SIZES = [256, 512, 1024]
/** A picture with fewer pixels than this is shown as it is: it takes 2 MB decoded. */
const MANY_PIXELS = 512 * 1024
/** So is an SVG smaller than this. */
const LONG_SVG_BYTES = 16 * 1024
const MAX_BYTES = 24 * 1024 * 1024
const MAX_COPIES = 256
/** Copies made at once. Each holds its whole picture meanwhile. */
const AT_ONCE = 2

/** The size of a copy. */
interface Size {
  width: number
  height: number
}

interface Job extends Size {
  blob: Blob
  waiting: Set<HTMLImageElement>
  started?: boolean
}

const SVG = 'image/svg+xml'
const PICTURE = /<img src="(blob:[^"]+)"([^>]*?;width:([\d.]+)px;height:([\d.]+)px")/g

export class SmallPictures {
  private copies = new Map<string, { url: string; bytes: number }>()
  private bytes = 0
  private jobs = new Map<string, Job>()
  private running = 0
  private disposed = false

  constructor(private readonly media: MediaCache) {}

  /** A slide's HTML for drawing at `scale`, with pictures that cost a lot left for `fill`. */
  html(html: string, scale: number): string {
    if (!html.includes('<img src="blob:')) return html
    const pixels = scale * (window.devicePixelRatio || 1)
    return html.replace(PICTURE, (all, url: string, rest: string, w: string, h: string) => {
      const size = this.size(url, Number(w), Number(h), pixels)
      return size ? `<img data-small="${size.width}x${size.height}" data-src="${url}"${rest}` : all
    })
  }

  /** How big a copy of a picture shown `w` by `h` should be, or null to show it as it is. */
  private size(url: string, w: number, h: number, pixels: number): Size | null {
    const from = this.media.source(url)
    if (!from) return null
    const longer = Math.max(w, h)
    const size = SIZES.find((s) => s >= longer * pixels)
    if (!size || !longer) return null
    const { blob } = from
    if (blob.type === SVG) {
      if (blob.size < LONG_SVG_BYTES) return null
      // An SVG keeps its proportions in the box it's shown in, so its copy has the box's.
      return whole((w / longer) * size, (h / longer) * size)
    }
    if (!from.width || !from.height || from.width * from.height < MANY_PIXELS) return null
    // Shown as wide and high as its box, whatever its own proportions: the copy keeps those.
    const k = Math.max((w / longer) * size / from.width, (h / longer) * size / from.height)
    if (k > 0.7) return null
    return whole(from.width * k, from.height * k)
  }

  /** Gives the pictures left out of the HTML in `root` their copies, now or once they're made. */
  fill(root: HTMLElement) {
    if (this.disposed) return
    for (const img of root.querySelectorAll<HTMLImageElement>('img[data-small]')) {
      const src = img.dataset.src!
      const from = this.media.source(src)
      const key = `${from?.id}:${img.dataset.small}`
      const hit = this.copies.get(key)
      if (hit) {
        // Used last, so let go last.
        this.copies.delete(key)
        this.copies.set(key, hit)
        img.src = hit.url
        continue
      }
      if (!from) {
        img.src = src
        continue
      }
      let job = this.jobs.get(key)
      if (!job) {
        const [width, height] = img.dataset.small!.split('x').map(Number)
        this.jobs.set(key, (job = { blob: from.blob, width, height, waiting: new Set() }))
      }
      job.waiting.add(img)
    }
    while (this.running < Math.min(AT_ONCE, this.jobs.size)) void this.run()
  }

  /** Makes copies until there are none left to start. */
  private async run() {
    this.running++
    for (;;) {
      const next = [...this.jobs].find(([, job]) => !job.started)
      if (this.disposed || !next) break
      const [key, job] = next
      job.started = true
      const shown = () => [...job.waiting].filter((img) => img.isConnected)
      // Scrolled past, or drawn again since.
      if (shown().length) {
        const copy = await make(job).catch(() => null)
        if (this.disposed) break
        const url = copy && URL.createObjectURL(copy)
        if (url) {
          this.copies.set(key, { url, bytes: copy.size })
          this.bytes += copy.size
          this.trim()
        }
        for (const img of shown()) img.src = url ?? img.dataset.src!
      }
      this.jobs.delete(key)
    }
    this.running--
  }

  /** Lets go of the ones used longest ago. A thumbnail showing one has loaded it already. */
  private trim() {
    for (const [key, { url, bytes }] of this.copies) {
      if (this.copies.size <= 1 || (this.copies.size <= MAX_COPIES && this.bytes <= MAX_BYTES)) break
      URL.revokeObjectURL(url)
      this.copies.delete(key)
      this.bytes -= bytes
    }
  }

  dispose() {
    this.disposed = true
    for (const { url } of this.copies.values()) URL.revokeObjectURL(url)
    this.copies.clear()
    this.jobs.clear()
    this.bytes = 0
  }
}

const whole = (width: number, height: number): Size => ({ width: Math.max(1, Math.round(width)), height: Math.max(1, Math.round(height)) })

async function make({ blob, width, height }: Job): Promise<Blob> {
  if (blob.type === SVG) return drawSvg(blob, width, height)
  const res = await callMediaWorker({ kind: 'shrink', blob, width, height }).catch(() => null)
  if (res?.kind === 'shrink') return res.blob
  // No canvas or decoder in the worker (an older WebKit).
  const { canvas } = await drawPicture(new Uint8Array(await blob.arrayBuffer()), blob.type, { maxSize: Math.max(width, height) })
  try {
    const type = isOpaque(canvas) ? 'image/jpeg' : 'image/png'
    return new Blob([(await encodeCanvas(canvas, type)) as Uint8Array<ArrayBuffer>], { type })
  } finally {
    canvas.width = canvas.height = 0
  }
}

/** An SVG as a PNG, drawn as an `<img>` shows it: whole, in the middle. */
async function drawSvg(blob: Blob, width: number, height: number): Promise<Blob> {
  const url = URL.createObjectURL(blob)
  const canvas = document.createElement('canvas')
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    const k = Math.min(width / (img.naturalWidth || width), height / (img.naturalHeight || height))
    const [w, h] = [(img.naturalWidth || width) * k, (img.naturalHeight || height) * k]
    canvas.width = width
    canvas.height = height
    canvas.getContext('2d')!.drawImage(img, (width - w) / 2, (height - h) / 2, w, h)
    const out = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/png'))
    if (!out) throw new Error('Couldn’t encode the picture.')
    return out
  } finally {
    URL.revokeObjectURL(url)
    canvas.width = canvas.height = 0
  }
}
