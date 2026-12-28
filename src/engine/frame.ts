// The frame around a selected object, on a slide and on a page of a Word document: where its handles
// go, and the box dragging one gives.

import type { CSSProperties } from 'react'

export const HANDLES = ['nw', 'n', 'ne', 'e', 'se', 's', 'sw', 'w'] as const
export type HandleName = (typeof HANDLES)[number]

/** An object's box before it's turned, and by how many degrees it is. */
export interface FrameBox {
  x: number
  y: number
  w: number
  h: number
  rot: number
}

/** A handle's place on a box `w` by `h`. */
export function handlePlace(h: HandleName, w: number, hh: number): CSSProperties {
  const x = h.includes('w') ? 0 : h.includes('e') ? w : w / 2
  const y = h.includes('n') ? 0 : h.includes('s') ? hh : hh / 2
  return { left: x, top: y }
}

export function cursorFor(h: HandleName, rot: number) {
  const order: HandleName[] = ['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw']
  const cursors = ['ns-resize', 'nesw-resize', 'ew-resize', 'nwse-resize']
  const i = (order.indexOf(h) + Math.round(rot / 45) + 8) % 8
  return cursors[i % 4]
}

/**
 * A box resized by dragging handle `h` by (`dx`, `dy`) pixels, measured along the box's
 * own (possibly rotated) axes; the opposite edge or corner stays put. `keep` keeps proportions.
 */
export function resized<B extends FrameBox>(b: B, h: HandleName, dx: number, dy: number, keep: boolean): B {
  const a = (-b.rot * Math.PI) / 180
  const lx = dx * Math.cos(a) - dy * Math.sin(a)
  const ly = dx * Math.sin(a) + dy * Math.cos(a)
  let w = b.w
  let hh = b.h
  if (h.includes('e')) w = b.w + lx
  if (h.includes('w')) w = b.w - lx
  if (h.includes('s')) hh = b.h + ly
  if (h.includes('n')) hh = b.h - ly
  w = Math.max(4, w)
  hh = Math.max(4, hh)
  if (keep && (h.length === 2 || keep)) {
    const k = Math.max(w / b.w, hh / b.h)
    if (h.length === 2) {
      w = b.w * k
      hh = b.h * k
    }
  }
  // Keep the opposite corner fixed, on the slide or page.
  const fx = h.includes('w') ? 1 : h.includes('e') ? 0 : 0.5
  const fy = h.includes('n') ? 1 : h.includes('s') ? 0 : 0.5
  const rot = (b.rot * Math.PI) / 180
  const anchor = (bw: number, bh: number, x: number, y: number) => {
    const cx = x + bw / 2
    const cy = y + bh / 2
    const ox = fx * bw - bw / 2
    const oy = fy * bh - bh / 2
    return { x: cx + ox * Math.cos(rot) - oy * Math.sin(rot), y: cy + ox * Math.sin(rot) + oy * Math.cos(rot) }
  }
  const fixed = anchor(b.w, b.h, b.x, b.y)
  const moved = anchor(w, hh, b.x, b.y)
  return { ...b, x: b.x + fixed.x - moved.x, y: b.y + fixed.y - moved.y, w, h: hh }
}

/** How far a box is turned when its turning handle, above it, is dragged to a point. `snap` turns it by 15° at a time. */
export function turnedTo(b: FrameBox, x: number, y: number, snap: boolean): number {
  let rot = (Math.atan2(y - b.y - b.h / 2, x - b.x - b.w / 2) * 180) / Math.PI + 90
  if (snap) rot = Math.round(rot / 15) * 15
  return ((rot % 360) + 360) % 360
}

/** A box that may be flipped too, before it's turned. */
export interface FlippedBox extends FrameBox {
  flipH: boolean
  flipV: boolean
}

/** Where on the slide or page a point of a box's own is. */
export function outOfBox(b: FlippedBox, [px, py]: [number, number]): [number, number] {
  const a = (b.rot * Math.PI) / 180
  const x = (px - b.w / 2) * (b.flipH ? -1 : 1)
  const y = (py - b.h / 2) * (b.flipV ? -1 : 1)
  return [b.x + b.w / 2 + x * Math.cos(a) - y * Math.sin(a), b.y + b.h / 2 + x * Math.sin(a) + y * Math.cos(a)]
}

/** Where in a box a point on the slide or page is, before the box is flipped and turned. */
export function intoBox(b: FlippedBox, [px, py]: [number, number]): [number, number] {
  const a = (b.rot * Math.PI) / 180
  const [dx, dy] = [px - b.x - b.w / 2, py - b.y - b.h / 2]
  const x = dx * Math.cos(a) + dy * Math.sin(a)
  const y = dy * Math.cos(a) - dx * Math.sin(a)
  return [(b.flipH ? -x : x) + b.w / 2, (b.flipV ? -y : y) + b.h / 2]
}
