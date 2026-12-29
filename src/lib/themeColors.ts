// A document's theme colors, and how one that's picked is said: `#8FAADC@accent1+40` is the theme's `accent1`, 40%
// lighter, and what that comes to. `say` and `said` in `crates/office-core/src/drawing/color.rs` read and write the same.

/** The theme's colors by the names Office's files have for them, in the order Office offers them: `bg1`, `tx1`, `bg2`, `tx2`, `accent1`… */
export type ThemeColors = [name: string, hex: string][]

/** A color without the theme's name for it: `#RRGGBB`, or `#RRGGBBAA`. */
export const plainColor = (color: string) => color.split('@')[0]

/** The theme's name for a color and how much lighter or darker it is: `accent1+40`. Empty for one that isn't the theme's. */
export const themeName = (color: string | null | undefined) => color?.split('@')[1] ?? ''

/**
 * How much lighter, or darker for less than 0, Office's five shades of a color are, by how light it is. These and where
 * one row ends are in LibreOffice too (`ComplexColor.hxx`), and PowerPoint's files have the same.
 */
const SHADES: [below: number, by: number[]][] = [
  [0.5, [50, 35, 25, 15, 5]],
  [50.5, [90, 75, 50, 25, 10]],
  [203.6, [80, 60, 40, -25, -50]],
  [254.6, [-10, -25, -50, -75, -90]],
  [256, [-5, -15, -25, -35, -50]],
]

const channels = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16))
const lightness = (rgb: number[]) => (Math.max(...rgb) + Math.min(...rgb)) / 2

/** `hex` lighter or darker by some percent, with the same hue and saturation. */
function shaded(hex: string, by: number): string {
  const rgb = channels(hex)
  const was = lightness(rgb) / 255
  const now = by < 0 ? was * (1 + by / 100) : was * (1 - by / 100) + by / 100
  // How far the channels can be from the lightness, which is what the saturation is a share of.
  const room = (l: number) => 1 - Math.abs(2 * l - 1)
  const scale = room(was) ? room(now) / room(was) : 0
  return `#${rgb.map((v) => Math.round((now + (v / 255 - was) * scale) * 255).toString(16).padStart(2, '0')).join('')}`.toUpperCase()
}

/** A color of the theme's by its name (`accent1`, `accent1+40`, `accent1-25`), or null if there's none. */
export function themeColor(theme: ThemeColors, name: string): string | null {
  const [, slot, by] = /^([a-z]+\d)([+-]\d{1,2})?$/.exec(name) ?? []
  const hex = theme.find(([n]) => n === slot)?.[1]
  return hex ? `${Number(by ?? 0) ? shaded(hex, Number(by)) : hex.toUpperCase()}@${name}` : null
}

/** Whether a color is one of the choices. `dk1` and `lt1` are the theme's own names for what a slide or page calls its text and background. */
export function isChoice(color: string | null | undefined, choice: { name: string; color: string }): boolean {
  const name = themeName(color)
  if (!/^(dk|lt)/.test(name)) return name === choice.name
  return /^(tx|bg)/.test(choice.name) && name.slice(3) === choice.name.slice(3) && plainColor(color!).slice(0, 7).toUpperCase() === plainColor(choice.color)
}

const NAMES: Record<string, string> = { bg: 'Background', tx: 'Text', accent: 'Accent' }

/** What there is to pick from, a row at a time: the colors themselves, and then their shades. */
export function themeChoices(theme: ThemeColors): { name: string; color: string; label: string }[] {
  const rows = [0, 1, 2, 3, 4, 5]
  return rows.flatMap((row) =>
    theme.map(([slot, hex]) => {
      const by = row ? SHADES.find(([below]) => lightness(channels(hex)) < below)![1][row - 1] : 0
      const name = `${slot}${by > 0 ? '+' : ''}${by || ''}`
      const label = `${NAMES[slot.slice(0, -1)]} ${slot.slice(-1)}`
      return { name, color: themeColor(theme, name)!, label: by ? `${label}, ${Math.abs(by)}% ${by > 0 ? 'lighter' : 'darker'}` : label }
    }),
  )
}
