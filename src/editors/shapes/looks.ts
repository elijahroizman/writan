// What Office offers for fills, lines and effects, by its own names for it.

import type { FillLook, GradientLook, ReflectionLook, ShadowLook, SolidLook } from '../../engine/looks'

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

export const DASHES = list({ solid: 'Solid', sysDot: 'Round dots', sysDash: 'Square dots', dash: 'Dashes', dashDot: 'Dash dot', lgDash: 'Long dashes', lgDashDot: 'Long dash dot', lgDashDotDot: 'Long dash dot dot' })

export const HEADS = list({ none: 'None', triangle: 'Arrow', arrow: 'Open arrow', stealth: 'Stealth arrow', diamond: 'Diamond', oval: 'Oval' })

/** An arrowhead's sizes, `width length`. */
export const HEAD_SIZES = [['sm', 'Narrow'], ['med', 'Medium'], ['lg', 'Wide']].flatMap(([w, wide]) => [['sm', 'short'], ['med', 'medium'], ['lg', 'long']].map(([l, long]) => ({ value: `${w} ${l}`, label: w === l && w === 'med' ? 'Medium' : `${wide}, ${long}` })))

export const GRADIENTS = list({ linear: 'Linear', circle: 'Radial', rect: 'Rectangular', shape: 'Path' })
export const FROM = list({ center: 'From center', tl: 'From top left', tr: 'From top right', bl: 'From bottom left', br: 'From bottom right' })
export const TILE_ALIGN = list({ tl: 'Top left', t: 'Top', tr: 'Top right', l: 'Left', ctr: 'Center', r: 'Right', bl: 'Bottom left', b: 'Bottom', br: 'Bottom right' })
export const TILE_FLIP = list({ none: 'Not mirrored', x: 'Mirrored across', y: 'Mirrored down', xy: 'Mirrored both ways' })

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

export const BEVELS = list({ circle: 'Round', relaxedInset: 'Relaxed inset', cross: 'Cross', coolSlant: 'Cool slant', angle: 'Angle', softRound: 'Soft round', convex: 'Convex', slope: 'Slope', divot: 'Divot', riblet: 'Riblet', hardEdge: 'Hard edge', artDeco: 'Art deco' })

export const MATERIALS = list({ matte: 'Matte', warmMatte: 'Warm matte', plastic: 'Plastic', metal: 'Metal', dkEdge: 'Dark edge', softEdge: 'Soft edge', flat: 'Flat', softmetal: 'Soft metal', powder: 'Powder', translucentPowder: 'Translucent powder', clear: 'Clear' })

export const LIGHTS = list({ threePt: 'Three point', balanced: 'Balanced', soft: 'Soft', harsh: 'Harsh', flood: 'Flood', contrasting: 'Contrasting', morning: 'Morning', sunrise: 'Sunrise', sunset: 'Sunset', chilly: 'Chilly', freezing: 'Freezing', flat: 'Flat', twoPt: 'Two point', glow: 'Glow', brightRoom: 'Bright room' })

type Angles = [number, number, number]

/** Office's ways to turn a shape: a camera, and its angles about x, y and z (`CAMERAS` in `drawing::look` has them too). */
export const ROTATIONS: { camera: string; label: string; rotation: Angles }[] = (
  [
    ['isometricLeftDown', 'Isometric: left down', 35, 45, 0],
    ['isometricRightUp', 'Isometric: right up', 35, 315, 0],
    ['isometricLeftUp', 'Isometric: left up', 325, 45, 0],
    ['isometricRightDown', 'Isometric: right down', 325, 315, 0],
    ['isometricTopUp', 'Isometric: top up', 324.6, 314.7, 60.2],
    ['isometricTopDown', 'Isometric: top down', 324.6, 45.3, 299.8],
    ['isometricBottomUp', 'Isometric: bottom up', 35.4, 45.3, 60.2],
    ['isometricBottomDown', 'Isometric: bottom down', 35.4, 314.7, 299.8],
    ['isometricOffAxis1Left', 'Off axis 1: left', 18, 64, 0],
    ['isometricOffAxis1Right', 'Off axis 1: right', 18, 334, 0],
    ['isometricOffAxis1Top', 'Off axis 1: top', 301.3, 306.5, 57.6],
    ['isometricOffAxis2Left', 'Off axis 2: left', 18, 26, 0],
    ['isometricOffAxis2Right', 'Off axis 2: right', 18, 296, 0],
    ['isometricOffAxis2Top', 'Off axis 2: top', 301.3, 53.5, 302.4],
    ['perspectiveFront', 'Perspective: front', 0, 0, 0],
    ['perspectiveLeft', 'Perspective: left', 0, 20, 0],
    ['perspectiveRight', 'Perspective: right', 0, 340, 0],
    ['perspectiveBelow', 'Perspective: below', 20, 0, 0],
    ['perspectiveAbove', 'Perspective: above', 340, 0, 0],
    ['perspectiveRelaxedModerately', 'Perspective: relaxed moderately', 324.8, 0, 0],
    ['perspectiveRelaxed', 'Perspective: relaxed', 309.6, 0, 0],
    ['perspectiveContrastingLeftFacing', 'Perspective: contrasting left', 10.4, 43.9, 356.4],
    ['perspectiveContrastingRightFacing', 'Perspective: contrasting right', 10.4, 316.1, 3.6],
    ['perspectiveHeroicLeftFacing', 'Perspective: heroic left', 349, 14.3, 2.6],
    ['perspectiveHeroicRightFacing', 'Perspective: heroic right', 349, 345.7, 357.4],
    ['perspectiveHeroicExtremeLeftFacing', 'Perspective: heroic extreme left', 8.1, 34.5, 357.1],
    ['perspectiveHeroicExtremeRightFacing', 'Perspective: heroic extreme right', 8.1, 325.5, 2.9],
    ['obliqueTopLeft', 'Oblique: top left', 0, 0, 0],
    ['obliqueTopRight', 'Oblique: top right', 0, 0, 0],
    ['obliqueBottomLeft', 'Oblique: bottom left', 0, 0, 0],
    ['obliqueBottomRight', 'Oblique: bottom right', 0, 0, 0],
  ] as const
).map(([camera, label, ...rotation]) => ({ camera, label, rotation }))

/** What makes a shape neither turned nor seen with perspective. */
export const UNTURNED = { camera: 'orthographicFront', rotation: [0, 0, 0] as Angles, lens: 45 }

/** Whether there's anything to a shape's three dimensions. */
export const isSolid = (s: SolidLook) => !!s.bevel || !!s.bottom || s.depth > 0 || s.contour > 0 || s.camera !== UNTURNED.camera || s.rotation.some(Boolean) || s.material === 'clear' || s.material === 'translucentPowder'

/** The preset that says the same as `look`, by its name. */
export const presetOf = <T extends object>(presets: { label: string; look: T }[], look: T) =>
  presets.find((p) => (Object.keys(p.look) as (keyof T)[]).every((k) => String(p.look[k]).toLowerCase() === String(look[k]).toLowerCase()))?.label ?? null

/** How solid a color is, in percent. */
export const opacityOf = (hex: string) => (hex.length > 7 ? Math.round((parseInt(hex.slice(7), 16) / 255) * 100) : 100)
export const withOpacity = (hex: string, percent: number) => hex.slice(0, 7) + (percent >= 100 ? '' : Math.round((Math.max(0, percent) / 100) * 255).toString(16).toUpperCase().padStart(2, '0'))
/** `now` as solid as `was`: a color picked for one that's partly clear. */
export const asSolidAs = (was: string, now: string) => withOpacity(`#${now.replace('#', '')}`, opacityOf(was))

/** A gradient as CSS, straight across whatever way it goes. */
export const across = (g: GradientLook) => `linear-gradient(90deg, ${g.stops.map(([at, hex]) => `${hex} ${at}%`).join(', ')})`

/** The one color to go on with as another kind of fill. */
export const mainColor = (fill: FillLook | null, none: string) =>
  !fill || fill.kind === 'none' || fill.kind === 'picture' ? none : fill.kind === 'color' ? fill.hex : fill.kind === 'gradient' ? (fill.stops[0]?.[1] ?? none) : fill.back

export const newGradient = (from: string, to: string): GradientLook => ({ kind: 'gradient', stops: [[0, from], [100, to]], angle: 90, from: 'center', turns: true })
