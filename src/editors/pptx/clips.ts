// Video and audio files for a slide: what one is, how big and long, and a poster for it.

import type { SlideClip, SlidesEngine } from '../../engine/slides/engine'
import { drawPlayButton } from './video'

/** What PowerPoint and the web engines Writan runs in both play, by extension. */
const TYPES: Record<string, string> = { mp4: 'video/mp4', m4v: 'video/mp4', mov: 'video/quicktime', mp3: 'audio/mpeg', m4a: 'audio/mp4', wav: 'audio/wav' }
export const CLIP_TYPES = Object.keys(TYPES)
/** The biggest one that goes in a presentation: all of it is in memory, once more while it's saved. */
export const MOST = 500 * 1000 * 1000

const typeOf = (name: string) => TYPES[name.split('.').pop()!.toLowerCase()] ?? ''

export interface ReadClip {
  video: boolean
  type: string
  poster: { bytes: Uint8Array; type: string }
  width: number
  height: number
  /** Milliseconds, 0 for one this system can't read. */
  length: number
}

const once = (el: EventTarget, event: string, ms: number) =>
  new Promise<void>((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(event)), ms)
    el.addEventListener(event, () => (clearTimeout(timer), resolve()), { once: true })
    el.addEventListener('error', () => (clearTimeout(timer), reject(new Error('unreadable'))), { once: true })
  })

function canvasOf(width: number, height: number) {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  return { canvas, ctx: canvas.getContext('2d')! }
}

async function bytesOf(canvas: HTMLCanvasElement, type: string) {
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.86))
  if (!blob) throw new Error('No poster')
  return { bytes: new Uint8Array(await blob.arrayBuffer()), type }
}

/** A loudspeaker on a round button, for a sound. */
function soundPoster() {
  const { canvas, ctx } = canvasOf(192, 192)
  ctx.fillStyle = '#3f3f46'
  ctx.beginPath()
  ctx.arc(96, 96, 92, 0, Math.PI * 2)
  ctx.fill()
  ctx.fillStyle = ctx.strokeStyle = '#fff'
  ctx.lineWidth = 9
  ctx.lineCap = ctx.lineJoin = 'round'
  ctx.beginPath()
  for (const [x, y] of [[48, 80], [66, 80], [92, 56], [92, 136], [66, 112], [48, 112]]) ctx.lineTo(x, y)
  ctx.closePath()
  ctx.fill()
  ctx.stroke()
  for (const r of [22, 44]) {
    ctx.beginPath()
    ctx.arc(98, 96, r, -0.8, 0.8)
    ctx.stroke()
  }
  return canvas
}

/** Reads a video or sound file, or gives null for one of another kind. */
export async function readClip(file: File): Promise<ReadClip | null> {
  const type = typeOf(file.name) || (Object.values(TYPES).includes(file.type) ? file.type : '')
  if (!type) return null
  const video = type.startsWith('video/')
  const url = URL.createObjectURL(new Blob([file], { type }))
  const el = document.createElement(video ? 'video' : 'audio')
  try {
    el.muted = true
    el.preload = 'auto'
    el.src = url
    const known = await once(el, 'loadedmetadata', 10_000).then(() => true, () => false)
    const length = known && Number.isFinite(el.duration) ? Math.round(el.duration * 1000) : 0
    if (!video) return { video, type, poster: await bytesOf(soundPoster(), 'image/png'), width: 96, height: 96, length }
    const v = el as HTMLVideoElement
    const [width, height] = known && v.videoWidth ? [v.videoWidth, v.videoHeight] : [1280, 720]
    const scale = Math.min(1, 1280 / width)
    const { canvas, ctx } = canvasOf(Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale)))
    ctx.fillStyle = '#111'
    ctx.fillRect(0, 0, canvas.width, canvas.height)
    // The very first picture is often black.
    const shown = known && (await seek(v, Math.min(0.1, v.duration / 2)))
    if (shown) ctx.drawImage(v, 0, 0, canvas.width, canvas.height)
    else drawPlayButton(ctx, canvas.width / 2, canvas.height / 2)
    return { video, type, poster: await bytesOf(canvas, 'image/jpeg'), width, height, length }
  } finally {
    el.removeAttribute('src')
    el.load()
    URL.revokeObjectURL(url)
  }
}

async function seek(v: HTMLVideoElement, to: number): Promise<boolean> {
  try {
    const seeked = once(v, 'seeked', 5000)
    v.currentTime = to
    await seeked
    return v.videoWidth > 0
  } catch {
    return false
  }
}

/** Something to play a clip from, which has to be let go of with `URL.revokeObjectURL`. Null when it isn't in the file. */
export function clipUrl(engine: SlidesEngine, clip: SlideClip): string | null {
  const bytes = clip.media && !engine.disposed ? engine.doc.media(clip.media) : undefined
  if (!clip.media || !bytes) return null
  // Out of the page's own memory: the web engine keeps a blob where it wants, on disk if it's big.
  return URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: engine.doc.mediaType(clip.media) }))
}
