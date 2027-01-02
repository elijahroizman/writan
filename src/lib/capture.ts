// Screenshots of the window as it shows, taken by the webview itself (src-tauri/src/snapshot.rs):
// a rendering report's picture of a document (lib/renderReport.ts), an agent's view of the
// document it works on (view_document) and of the whole window (view_app). The picture is the
// screen's own pixels, so it shows exactly what people see, colors and fonts included. Only the
// desktop app can take one; a browser doesn't let a page photograph itself.

import { isTauri } from './platform'

/** A part of the window, in CSS pixels from its top left. */
export interface Area {
  x: number
  y: number
  width: number
  height: number
}

/** Whether this Writan can take a screenshot of its window. */
export const canScreenshot = isTauri

export interface CaptureOptions {
  /** Picture pixels per CSS pixel. Default: the screen's. */
  scale?: number
  /** At most this many pixels wide. */
  maxWidth?: number
  /** At most this many pixels tall. */
  maxHeight?: number
  /** A selector for what to leave out of the picture: hidden while it's taken. */
  hide?: string
}

/** Two frames: the page has drawn what changed before them. */
export const painted = () => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())))

async function screenshot(): Promise<ImageBitmap> {
  const { invoke } = await import('@tauri-apps/api/core')
  const png = await invoke<ArrayBuffer | Uint8Array | number[]>('window_snapshot')
  const bytes = png instanceof ArrayBuffer ? new Uint8Array(png) : png instanceof Uint8Array ? png : new Uint8Array(png)
  return createImageBitmap(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: 'image/png' }))
}

/** The part of `area` inside the window. */
function onScreen(area: Area): Area | null {
  const x0 = Math.max(0, area.x)
  const y0 = Math.max(0, area.y)
  const x1 = Math.min(window.innerWidth, area.x + area.width)
  const y1 = Math.min(window.innerHeight, area.y + area.height)
  return x1 - x0 >= 1 && y1 - y0 >= 1 ? { x: x0, y: y0, width: x1 - x0, height: y1 - y0 } : null
}

/**
 * A screenshot of `target`, an element or an area of the window, cropped to the part that's on
 * screen. Throws when none of it is.
 */
export async function capture(target: Element | Area, options: CaptureOptions = {}): Promise<HTMLCanvasElement> {
  if (!canScreenshot) throw new Error('Only the desktop app can take a screenshot.')
  let hidden: HTMLStyleElement | null = null
  let shot: ImageBitmap
  let area: Area | null
  try {
    if (options.hide) {
      hidden = document.createElement('style')
      hidden.textContent = `${options.hide}{visibility:hidden!important}`
      document.head.append(hidden)
      await painted()
    }
    const box = target instanceof Element ? target.getBoundingClientRect() : target
    area = onScreen({ x: box.x, y: box.y, width: box.width, height: box.height })
    if (!area) throw new Error('That part of the window isn’t on screen.')
    shot = await screenshot()
  } finally {
    hidden?.remove()
  }
  try {
    // The screenshot's pixels per CSS pixel: the screen's scale, and any zoom.
    const k = shot.width / window.innerWidth
    let scale = options.scale ?? k
    if (options.maxWidth) scale = Math.min(scale, options.maxWidth / area.width)
    if (options.maxHeight) scale = Math.min(scale, options.maxHeight / area.height)
    const canvas = document.createElement('canvas')
    canvas.width = Math.max(1, Math.round(area.width * scale))
    canvas.height = Math.max(1, Math.round(area.height * scale))
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('The screenshot couldn’t be drawn.')
    ctx.imageSmoothingQuality = 'high'
    ctx.drawImage(shot, area.x * k, area.y * k, area.width * k, area.height * k, 0, 0, canvas.width, canvas.height)
    return canvas
  } finally {
    shot.close()
  }
}

export async function canvasPng(canvas: HTMLCanvasElement): Promise<Uint8Array> {
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
  if (!blob) throw new Error('The screenshot could not be made.')
  return new Uint8Array(await blob.arrayBuffer())
}
