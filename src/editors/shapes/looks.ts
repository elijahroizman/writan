// What Office offers for fills, lines and effects, by its own names for it.

import type { FillLook, GradientLook, ReflectionLook, ShadowLook } from '../../engine/looks'
import { plainColor, themeName } from '../../lib/themeColors'

const list = (of: Record<string, string>) => Object.entries(of).map(([value, label]) => ({ value, label }))

/** Office's patterns, in its order. */
export const PATTERNS = list({
  pct5: '5%', pct10: '10%', pct20: '20%', pct25: '25%', pct30: '30%', pct40: '40%', pct50: '50%', pct60: '60%', pct70: '70%', pct75: '75%', pct80: '80%', pct90: '90%',
  ltDnDiag: 'Light downward diagonal', ltUpDiag: 'Light upward diagonal', dkDnDiag: 'Dark downward diagonal', dkUpDiag: 'Dark upward diagonal', wdDnDiag: 'Wide downward diagonal', wdUpDiag: 'Wide upward diagonal',
  ltVert: 'Light vertical', ltHorz: 'Light horizontal', narVert: 'Narrow vertical', narHorz: 'Narrow horizontal', dkVert: 'Dark vertical', dkHorz: 'Dark horizontal',
  dashDnDiag: 'Dashed downward diagonal', dashUpDiag: 'Dashed upward diagonal', dashHorz: 'Dashed horizontal', dashVert: 'Dashed vertical',
  smConfetti: 'Small confetti', lgConfetti: 'Large confetti', zigZag: 'Zigzag', wave: 'Wave', diagBrick: 'Diagonal brick', horzBrick: 'Horizontal brick', weave: 'Weave', plaid: 'Plaid', divot: 'Divot',
  dotGrid: 'Dotted grid', dotDmnd: 'Dotted diamond', shingle: 'Shingle', trellis: 'Trellis', sphere: 'Sphere', smGrid: 'Small grid', lgGrid: 'Large grid', smCheck: 'Small checkerboard', lgCheck: 'Large checkerboard', openDmnd: 'Outlined diamond', solidDmnd: 'Solid diamond',
})

/** Excel's patterns for cells, by its names for them. */
export const CELL_PATTERNS = list({
  darkGray: '75% gray', mediumGray: '50% gray', lightGray: '25% gray', gray125: '12.5% gray', gray0625: '6.25% gray',
  darkHorizontal: 'Horizontal stripes', darkVertical: 'Vertical stripes', darkDown: 'Reverse diagonal stripes', darkUp: 'Diagonal stripes', darkGrid: 'Diagonal crosshatch', darkTrellis: 'Thick diagonal crosshatch',
  lightHorizontal: 'Thin horizontal stripes', lightVertical: 'Thin vertical stripes', lightDown: 'Thin reverse diagonal stripes', lightUp: 'Thin diagonal stripes', lightGrid: 'Thin horizontal crosshatch', lightTrellis: 'Thin diagonal crosshatch',
})

export const DASHES = list({ solid: 'Solid', sysDot: 'Round dots', sysDash: 'Square dots', dash: 'Dashes', dashDot: 'Dash dot', lgDash: 'Long dashes', lgDashDot: 'Long dash dot', lgDashDotDot: 'Long dash dot dot' })

export const HEADS = list({ none: 'None', triangle: 'Arrow', arrow: 'Open arrow', stealth: 'Stealth arrow', diamond: 'Diamond', oval: 'Oval' })

/** An arrowhead's sizes, `width length`. */
export const HEAD_SIZES = [['sm', 'Narrow'], ['med', 'Medium'], ['lg', 'Wide']].flatMap(([w, wide]) => [['sm', 'short'], ['med', 'medium'], ['lg', 'long']].map(([l, long]) => ({ value: `${w} ${l}`, label: w === l && w === 'med' ? 'Medium' : `${wide}, ${long}` })))

export const GRADIENTS = list({ linear: 'Linear', circle: 'Radial', rect: 'Rectangular', shape: 'Path' })
export const FROM = list({ center: 'From center', tl: 'From top left', tr: 'From top right', bl: 'From bottom left', br: 'From bottom right' })

const DIRECTIONS: [name: string, angle: number, stays: string][] = [
  ['Bottom right', 45, 'tl'],
  ['Bottom', 90, 't'],
  ['Bottom left', 135, 'tr'],
  ['Right', 0, 'l'],
  ['Left', 180, 'r'],
  ['Top right', 315, 'bl'],
  ['Top', 270, 'b'],
  ['Top left', 225, 'br'],
]

const plain = { inner: false, scale: [100, 100] as [number, number], lean: [0, 0] as [number, number], turns: false }

/**
 * The shadows of Office's gallery. Their numbers are in PhpSpreadsheet's `Chart/Properties.php` too (MIT,
 * https://github.com/PHPOffice/PhpSpreadsheet).
 */
export const SHADOWS: { label: string; look: ShadowLook }[] = [
  ...DIRECTIONS.map(([label, angle, align]) => ({ label, look: { ...plain, color: '#00000066', blur: 4, distance: 3, angle, align } })),
  { label: 'All around', look: { ...plain, color: '#00000066', blur: 5, distance: 0, angle: 0, scale: [102, 102], align: 'ctr' } },
  ...DIRECTIONS.map(([label, angle]) => ({ label: `Inside: ${label.toLowerCase()}`, look: { ...plain, inner: true, color: '#00000080', blur: 5, distance: 4, angle, align: 'b', turns: true } })),
  { label: 'Inside: all around', look: { ...plain, inner: true, color: '#000000', blur: 9, distance: 0, angle: 0, align: 'b', turns: true } },
  { label: 'Perspective: top left', look: { ...plain, color: '#00000033', blur: 6, distance: 0, angle: 225, scale: [100, 23], lean: [20, 0], align: 'br' } },
  { label: 'Perspective: top right', look: { ...plain, color: '#00000033', blur: 6, distance: 0, angle: 315, scale: [100, 23], lean: [-20, 0], align: 'bl' } },
  { label: 'Perspective: below', look: { ...plain, color: '#00000026', blur: 12, distance: 25, angle: 90, scale: [90, -19], align: 'b' } },
  { label: 'Perspective: bottom left', look: { ...plain, color: '#00000033', blur: 6, distance: 1, angle: 135, scale: [100, -23], lean: [13.34, 0], align: 'br' } },
  { label: 'Perspective: bottom right', look: { ...plain, color: '#00000033', blur: 6, distance: 1, angle: 45, scale: [100, -23], lean: [-13.34, 0], align: 'bl' } },
]

/** The reflections of Office's gallery. */
export const REFLECTIONS: { label: string; look: ReflectionLook }[] = [
  ['Tight', [52, 35, 0], [50, 38.5, 4], [50, 40, 8]] as const,
  ['Half', [50, 55, 0], [50, 55.5, 4], [50, 55.5, 8]] as const,
  ['Full', [50, 90, 0], [50, 90, 4], [50, 92, 8]] as const,
].flatMap(([name, ...sizes]) => sizes.map(([alpha, size, distance]) => ({ label: distance ? `${name}, ${distance} pt away` : `${name}, touching`, look: { alpha, size, blur: 0.5, distance } })))

/** The preset that says the same as `look`, by its name. */
export const presetOf = <T extends object>(presets: { label: string; look: T }[], look: T) =>
  presets.find((p) => (Object.keys(p.look) as (keyof T)[]).every((k) => String(p.look[k]).toLowerCase() === String(look[k]).toLowerCase()))?.label ?? null

/** How solid a color is, in percent. */
export function opacityOf(color: string) {
  const clear = plainColor(color).slice(7)
  return clear ? Math.round((parseInt(clear, 16) / 255) * 100) : 100
}
export function withOpacity(color: string, percent: number) {
  const name = themeName(color)
  const clear = percent >= 100 ? '' : Math.round((Math.max(0, percent) / 100) * 255).toString(16).toUpperCase().padStart(2, '0')
  return color.slice(0, 7) + clear + (name && `@${name}`)
}
/** `now` as solid as `was`: a color picked for one that's partly clear. */
export const asSolidAs = (was: string, now: string) => withOpacity(`#${now.replace('#', '')}`, opacityOf(was))

/** A gradient as CSS, straight across whatever way it goes. */
export const across = (g: GradientLook) => `linear-gradient(90deg, ${g.stops.map(([at, hex]) => `${plainColor(hex)} ${at}%`).join(', ')})`

/** The one color to go on with as another kind of fill. */
export const mainColor = (fill: FillLook | null, none: string) =>
  !fill || fill.kind === 'none' || fill.kind === 'picture' ? none : fill.kind === 'color' ? fill.hex : fill.kind === 'gradient' ? (fill.stops[0]?.[1] ?? none) : fill.back

export const newGradient = (from: string, to: string): GradientLook => ({ kind: 'gradient', stops: [[0, from], [100, to]], angle: 90, from: 'center', turns: true })
