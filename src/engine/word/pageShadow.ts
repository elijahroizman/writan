// The soft shadow around a page, as a small picture for WebKit, which blurs a CSS one again each time any of the
// page is drawn. Without a graphics card that takes longer than a frame. The corners are drawn as they are and
// the edges stretched, so one picture fits every page at every zoom.

import { useSyncExternalStore } from 'react'
import { webKit } from '../host'
import { boxCoverage, png } from '../shadows'

/** Each shadow's distance down, blur and strength: the blurred ones of `.docx-page` in pages.css. */
const LIGHT = [[1, 3, 0.12], [4, 14, 0.06]]
const DARK = [[4, 14, 0.35]]
/** How far past the page the picture goes, and how big its corners are. */
const REACH = 24
const CORNER = 48
const SIZE = 2 * CORNER + 2

/** Two at most for each of light and dark: for a screen with one pixel to a CSS pixel, and for sharper ones. */
const made = new Map<string, string>()

function picture(dark: boolean, scale: number): string {
  const key = `${dark}${scale}`
  let url = made.get(key)
  if (!url) {
    const side = SIZE * scale
    const clear = new Float32Array(side * side).fill(1)
    for (const [down, blur, strength] of dark ? DARK : LIGHT) {
      const { alpha } = boxCoverage(SIZE, SIZE, [REACH, 0, 0], blur / 2, scale)
      const from = down * scale * side
      for (let i = from; i < clear.length; i++) clear[i] *= 1 - (alpha[i - from] / 255) * strength
    }
    url = URL.createObjectURL(new Blob([png(Uint8Array.from(clear, (c) => Math.round((1 - c) * 255)), side, side, 0, 1)], { type: 'image/png' }))
    made.set(key, url)
  }
  return url
}

const sharp = webKit ? window.matchMedia('(min-resolution: 1.01dppx)') : null
const watchSharp = (fn: () => void) => {
  sharp?.addEventListener('change', fn)
  return () => sharp?.removeEventListener('change', fn)
}

/** The `border-image` that draws a page's shadow, or null where CSS draws it fast. */
export function usePageShadow(dark: boolean): string | null {
  const scale = useSyncExternalStore(watchSharp, () => (sharp?.matches ? 2 : 1))
  return webKit ? `url("${picture(dark, scale)}") ${CORNER * scale} / ${CORNER}px / ${REACH}px stretch` : null
}
