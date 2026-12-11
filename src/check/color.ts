// Colors as the engine writes them (#RGB, #RRGGBB, #RRGGBBAA, rgb() and rgba()), and how
// readable one is on another (WCAG 2's contrast ratio).

export interface Rgba {
  r: number
  g: number
  b: number
  a: number
}

export function parseColor(css: string | undefined | null): Rgba | null {
  if (!css) return null
  const s = css.trim().toLowerCase()
  const hex = /^#([0-9a-f]{3,8})$/.exec(s)
  if (hex) {
    let h = hex[1]
    if (h.length === 3 || h.length === 4) h = [...h].map((c) => c + c).join('')
    if (h.length !== 6 && h.length !== 8) return null
    const n = (i: number) => parseInt(h.slice(i, i + 2), 16)
    return { r: n(0), g: n(2), b: n(4), a: h.length === 8 ? n(6) / 255 : 1 }
  }
  const fn = /^rgba?\(([^)]+)\)$/.exec(s)
  if (fn) {
    const parts = fn[1].split(/[\s,/]+/).filter(Boolean)
    if (parts.length < 3) return null
    const channel = (v: string) => (v.endsWith('%') ? (parseFloat(v) * 255) / 100 : parseFloat(v))
    const alpha = parts[3] === undefined ? 1 : parts[3].endsWith('%') ? parseFloat(parts[3]) / 100 : parseFloat(parts[3])
    const c = { r: channel(parts[0]), g: channel(parts[1]), b: channel(parts[2]), a: alpha }
    return [c.r, c.g, c.b, c.a].every(Number.isFinite) ? c : null
  }
  if (s === 'white') return { r: 255, g: 255, b: 255, a: 1 }
  if (s === 'black') return { r: 0, g: 0, b: 0, a: 1 }
  return null
}

/** `top` laid over `under`. */
export function over(top: Rgba, under: Rgba): Rgba {
  const a = Math.max(0, Math.min(1, top.a))
  return { r: top.r * a + under.r * (1 - a), g: top.g * a + under.g * (1 - a), b: top.b * a + under.b * (1 - a), a: 1 }
}

function luminance(c: Rgba): number {
  const lin = (v: number) => {
    const s = v / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  }
  return 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/** From 1 (the same) to 21 (black on white). */
export function contrast(a: Rgba, b: Rgba): number {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p)
  return (x + 0.05) / (y + 0.05)
}

export const WHITE: Rgba = { r: 255, g: 255, b: 255, a: 1 }
export const BLACK: Rgba = { r: 0, g: 0, b: 0, a: 1 }

/** The contrast text needs to be easy to read: 3:1 for large text (18 pt, or 14 pt bold), 4.5:1 otherwise. */
export const neededContrast = (px: number, bold: boolean) => (px >= 24 || (bold && px >= 18.6) ? 3 : 4.5)
