// The colors in an animation's markup, as they are with a deck's theme.

export type Rgb = [number, number, number]

/** A deck's theme colors, by their names in it: `accent1`, `dk1`. */
export interface Palette {
  colors: Record<string, string>
}

const THEME: Record<string, string> = { tx1: 'dk1', bg1: 'lt1', tx2: 'dk2', bg2: 'lt2' }

/** What an animation's color, `RRGGBB` or a theme's name for one, is in `palette`. */
export const themed = (color: string, palette: Palette): string | null =>
  /^[0-9a-f]{6}$/i.test(color) ? color.toUpperCase() : (palette.colors[THEME[color] ?? color]?.replace('#', '').toUpperCase() ?? null)

function hex(text: string): Rgb | null {
  const m = /^#?([0-9a-f]{6})$/i.exec(text)
  return m ? ([0, 2, 4].map((i) => parseInt(m[1].slice(i, i + 2), 16)) as Rgb) : null
}

/** A color element's (`a:srgbClr`, `a:schemeClr`). */
export function resolved(el: Element, palette: Palette): Rgb | null {
  const val = el.getAttribute('val') ?? ''
  const base = el.localName === 'schemeClr' ? hex(palette.colors[THEME[val] ?? val] ?? '') : hex(val)
  if (!base) return null
  let [h, s, l] = toHsl(base)
  for (const c of el.children) {
    const v = Number(c.getAttribute('val')) / 100_000
    if (c.localName === 'lumMod') l *= v
    else if (c.localName === 'lumOff') l += v
    else if (c.localName === 'satMod') s *= v
    else if (c.localName === 'shade') l *= v
    else if (c.localName === 'tint') l = 1 - (1 - l) * v
  }
  return el.children.length ? fromHsl([h, s, l]) : base
}

export function toHsl([r, g, b]: Rgb): [number, number, number] {
  const [x, y, z] = [r / 255, g / 255, b / 255]
  const [max, min] = [Math.max(x, y, z), Math.min(x, y, z)]
  const l = (max + min) / 2
  const d = max - min
  if (!d) return [0, 0, l]
  const s = d / (1 - Math.abs(2 * l - 1))
  const h = max === x ? ((y - z) / d + 6) % 6 : max === y ? (z - x) / d + 2 : (x - y) / d + 4
  return [h * 60, s, l]
}

export function fromHsl([h, s, l]: [number, number, number]): Rgb {
  const clamp = (v: number) => Math.max(0, Math.min(1, v))
  ;[s, l] = [clamp(s), clamp(l)]
  const a = s * Math.min(l, 1 - l)
  const f = (n: number) => {
    const k = (n + (((h % 360) + 360) % 360) / 30) % 12
    return Math.round(255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))))
  }
  return [f(0), f(8), f(4)]
}

/** The same as `RRGGBB`. */
export function hexOf(el: Element, palette: Palette): string | null {
  const color = resolved(el, palette)
  return color && color.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('').toUpperCase()
}
