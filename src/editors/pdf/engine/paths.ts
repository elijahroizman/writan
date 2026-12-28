import type { Box } from './protocol'

/** The rectangles that make up an area with only upright and level edges, however many
 * outlines it has. `outlines` hold their corners in order. */
export function rectangles(outlines: [number, number][][]): Box[] {
  const near = (values: number[]) => values.sort((a, b) => a - b).filter((v, i, all) => !i || v - all[i - 1] > 0.05)
  const uprights: { x: number; top: number; bottom: number }[] = []
  for (const points of outlines) {
    for (let i = 0; i < points.length; i++) {
      const [x0, y0] = points[i]
      const [x1, y1] = points[(i + 1) % points.length]
      if (Math.abs(x0 - x1) <= 0.5 && Math.abs(y0 - y1) > 0.05) uprights.push({ x: (x0 + x1) / 2, top: Math.min(y0, y1), bottom: Math.max(y0, y1) })
    }
  }
  const ys = near(uprights.flatMap((e) => [e.top, e.bottom]))
  const out: Box[] = []
  let open: Box[] = []
  for (let i = 1; i < ys.length; i++) {
    const [y, h] = [ys[i - 1], ys[i] - ys[i - 1]]
    const xs = uprights.filter((e) => e.top <= y + h / 2 && e.bottom >= y + h / 2).map((e) => e.x).sort((a, b) => a - b)
    const band: Box[] = []
    for (let k = 1; k < xs.length; k += 2) {
      if (xs[k] - xs[k - 1] < 0.1) continue
      // A stretch as wide as the one above it carries on from it.
      const above = open.find((b) => Math.abs(b.x - xs[k - 1]) < 0.1 && Math.abs(b.x + b.w - xs[k]) < 0.1)
      if (above) {
        above.h += h
        band.push(above)
      } else {
        const box = { x: xs[k - 1], y, w: xs[k] - xs[k - 1], h }
        out.push(box)
        band.push(box)
      }
    }
    open = band
  }
  return out
}
