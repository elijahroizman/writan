// Fills, lines and effects as agents give them, for the shapes of any document: a color, or an object for more.

import { CELL_PATTERNS, FROM, opacityOf, PATTERNS, REFLECTIONS, SHADOWS, withOpacity } from '../../editors/shapes/looks'
import { LINES, SHAPE_GROUPS } from '../../editors/shapes/shapes'
import type { ThemeColors } from '../../lib/themeColors'
import type { EffectsLook, FillLook, GradientLook, HeadLook, LooksPatch } from '../../engine/looks'
import { type Args, bool, num, pickedColor, str, ToolError } from './common'

export const KIND = 'rectangle, rounded rectangle, oval, triangle, diamond, star, arrow, line, or any other of Office’s preset shapes by its name in the file, like "hexagon", "chevron", "wedgeRoundRectCallout", "flowChartDecision" or "bentConnector3".'

export const LOOK_ARGS = {
  fill: {
    type: ['string', 'object'],
    description:
      'A color like "#1F4E79", or "#1F4E7980" to see through it, or "none". Or {"gradient": ["#1F4E79", "#FFFFFF"], "angle": 90}, with "type": "radial" for one from the center and "at": [0, 100] for where the colors are. Or {"pattern": "wdUpDiag", "color": "#1F4E79", "behind": "#FFFFFF"}. In Word and PowerPoint a color can be the theme’s, like "accent1", "accent1+40" (40% lighter) or "bg1". Or {"picture": {"path", "url" or "data"}}, with "tile": true to repeat it and "opacity" in percent.',
  },
  outline: { type: 'string', description: 'A color like "#1F4E79", or "none".' },
  outline_width: { type: 'number', description: 'In points.' },
  outline_dash: { type: 'string', enum: ['solid', 'sysDot', 'sysDash', 'dash', 'dashDot', 'lgDash', 'lgDashDot', 'lgDashDotDot'] },
  arrowheads: { type: 'string', enum: ['none', 'start', 'end', 'both'], description: 'For a line.' },
  effects: {
    type: 'object',
    description:
      'Only what changes, and "none" takes one away. shadow: where it falls, like "bottom right", "inside: top", "perspective: below" or "all around", or {"color": "#00000066", "blur": 4, "distance": 3, "angle": 45}. glow: {"color", "size"}. soft_edges: points. reflection: "tight, touching", "half, 4 pt away", "full, touching"….',
    properties: { shadow: { type: ['string', 'object'] }, glow: { type: ['string', 'object'] }, soft_edges: { type: 'number' }, reflection: { type: 'string' } },
  },
}

const BACKGROUND = { ...LOOK_ARGS.fill, description: `${LOOK_ARGS.fill.description} "none" gives back what it would have.` }
export { BACKGROUND as BACKGROUND_ARG }

const object = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)

/** `#RRGGBB`, or `#RRGGBBAA` for one that's partly clear, and one of the `theme`'s with its name. */
function tint(v: unknown, what: string, theme: ThemeColors): string {
  const clear = /^(#?[0-9a-f]{6})([0-9a-f]{2})(@.*)?$/i.exec(String(v).trim())
  if (!clear) return pickedColor(String(v), what, theme)
  return withOpacity(pickedColor(clear[1] + (clear[3] ?? ''), what, theme), opacityOf(`#000000${clear[2]}`))
}

function number(v: unknown, what: string, least: number, most: number): number {
  if (typeof v !== 'number' || !Number.isFinite(v) || v < least || v > most) throw new ToolError(`${what} is a number from ${least} to ${most}.`)
  return v
}

function gradient(v: Record<string, unknown>, what: string, theme: ThemeColors): GradientLook {
  const colors = v.gradient
  if (!Array.isArray(colors) || colors.length < 2 || colors.length > 10) throw new ToolError(`${what}’s gradient is a list of 2 to 10 colors.`)
  const at = v.at ?? colors.map((_, i) => Math.round((i / (colors.length - 1)) * 100))
  if (!Array.isArray(at) || at.length !== colors.length) throw new ToolError(`${what}’s at has a place for each color, from 0 to 100.`)
  const types: Record<string, GradientLook['path']> = { linear: undefined, radial: 'circle', rectangular: 'rect', path: 'shape' }
  const type = String(v.type ?? 'linear')
  if (!Object.hasOwn(types, type)) throw new ToolError(`${what}’s type is ${Object.keys(types).join(', ')}.`)
  const stops = colors.map((c, i): [number, string] => [number(at[i], 'Each place in at', 0, 100), tint(c, what, theme)])
  return { kind: 'gradient', stops, path: types[type], angle: number(v.angle ?? 0, 'angle', -360, 360), from: 'center', turns: true }
}

const patternOf = (patterns: typeof PATTERNS, v: Record<string, unknown>, what: string, theme: ThemeColors): FillLook => {
  const preset = patterns.find((p) => p.value === v.pattern || p.label.toLowerCase() === String(v.pattern).toLowerCase())?.value
  if (!preset) throw new ToolError(`There’s no pattern “${String(v.pattern)}”. They are ${patterns.map((p) => p.value).join(', ')}.`)
  return { kind: 'pattern', preset, fore: tint(v.color ?? '#000000', what, theme), back: tint(v.behind ?? '#FFFFFF', what, theme) }
}

export const CELL_FILL_ARG = {
  type: ['string', 'object'],
  description: 'Like "#DDEBF7", or "" for none. Or {"gradient": ["#1F4E79", "#FFFFFF"], "angle": 90}, or with "from": "center", "tl", "tr", "bl" or "br" in place of the angle. Or {"pattern": "lightUp", "color": "#1F4E79", "behind": "#FFFFFF"}.',
}

/** A fill an agent gave for cells of Excel, which has patterns of its own for them. */
export function cellFillOf(v: unknown, theme: ThemeColors): FillLook {
  if (typeof v === 'string') return ['', 'none'].includes(v.trim().toLowerCase()) ? { kind: 'none' } : { kind: 'color', hex: pickedColor(v, 'The fill', theme) }
  if (object(v) && v.pattern !== undefined) return patternOf(CELL_PATTERNS, v, 'The fill', theme)
  if (!object(v) || v.gradient === undefined) throw new ToolError(`That isn’t a fill. Give ${CELL_FILL_ARG.description}`)
  const look = gradient({ ...v, type: undefined }, 'The fill', theme)
  if (v.from === undefined) return look
  const from = FROM.find((f) => f.value === v.from)?.value
  if (!from) throw new ToolError(`from is ${FROM.map((f) => f.value).join(', ')}.`)
  return { ...look, path: 'rect', from: from as GradientLook['from'] }
}

/** A fill an agent gave. `picture` adds its picture to the document, and gives its media id. */
async function fillOf(v: unknown, what: string, theme: ThemeColors, picture?: (from: Args) => Promise<string>): Promise<FillLook> {
  if (typeof v === 'string') return v.trim().toLowerCase() === 'none' ? { kind: 'none' } : { kind: 'color', hex: tint(v, what, theme) }
  if (object(v) && v.gradient !== undefined && picture) return gradient(v, what, theme)
  if (object(v) && v.pattern !== undefined && picture) return patternOf(PATTERNS, v, what, theme)
  if (object(v) && object(v.picture) && picture) {
    const alpha = number(v.opacity ?? 100, 'opacity', 0, 100)
    const tile = v.tile ? { x: 0, y: 0, width: 100, height: 100, align: 'tl', flip: 'none' as const } : undefined
    return { kind: 'picture', media: await picture(v.picture as Args), alpha, offsets: [0, 0, 0, 0], tile, turns: true }
  }
  throw new ToolError(`${what} isn’t a fill. Give ${picture ? LOOK_ARGS.fill.description : LOOK_ARGS.outline.description}`)
}

export const fillArg = (args: Args, name: string, theme: ThemeColors, picture?: (from: Args) => Promise<string>) => (args[name] === undefined ? undefined : fillOf(args[name], name, theme, picture))

function effectsOf(v: unknown, theme: ThemeColors): Partial<EffectsLook> {
  if (!object(v)) throw new ToolError('effects is an object with shadow, glow, soft_edges or reflection.')
  const out: Partial<EffectsLook> = {}
  const none = (x: unknown) => x === null || (typeof x === 'string' && x.trim().toLowerCase() === 'none')
  const named = <T>(presets: { label: string; look: T }[], x: unknown, what: string): T => {
    const found = presets.find((p) => p.label.toLowerCase() === String(x).trim().toLowerCase())
    if (!found) throw new ToolError(`There’s no ${what} “${String(x)}”. They are ${presets.map((p) => p.label.toLowerCase()).join('; ')}.`)
    return found.look
  }
  if (v.shadow !== undefined) {
    if (none(v.shadow)) out.shadow = null
    else if (object(v.shadow)) {
      const { color, blur, distance, angle } = v.shadow
      const plain = SHADOWS[0].look
      out.shadow = { ...plain, color: color === undefined ? plain.color : tint(color, 'The shadow', theme), blur: number(blur ?? plain.blur, 'blur', 0, 200), distance: number(distance ?? plain.distance, 'distance', 0, 200), angle: (number(angle ?? plain.angle, 'angle', -360, 360) + 360) % 360 }
    } else out.shadow = named(SHADOWS, v.shadow, 'shadow')
  }
  if (v.glow !== undefined) {
    if (!none(v.glow) && !object(v.glow)) throw new ToolError('glow is {"color", "size"}, or "none".')
    const glow = v.glow as { color?: unknown; size?: unknown } | null
    out.glow = none(v.glow) ? null : { color: glow?.color === undefined ? withOpacity('#FFC000', 40) : tint(glow.color, 'The glow', theme), size: number(glow?.size ?? 8, 'size', 0, 200) }
  }
  if (v.soft_edges !== undefined) out.soft = none(v.soft_edges) ? null : number(v.soft_edges, 'soft_edges', 0, 200) || null
  if (v.reflection !== undefined) out.reflection = none(v.reflection) ? null : named(REFLECTIONS, v.reflection, 'reflection')
  if (!Object.keys(out).length) throw new ToolError('effects has shadow, glow, soft_edges or reflection.')
  return out
}

/** The look an agent asked for, all of it checked; null when it asked for none. `theme` has the colors it can name. */
export async function looksArg(args: Args, picture: (from: Args) => Promise<string>, theme: ThemeColors = []): Promise<LooksPatch | null> {
  const outline = await fillArg(args, 'outline', theme)
  const width = num(args, 'outline_width')
  const dash = str(args, 'outline_dash')
  const heads = str(args, 'arrowheads')
  if (dash !== undefined && !LOOK_ARGS.outline_dash.enum.includes(dash)) throw new ToolError(`outline_dash is ${LOOK_ARGS.outline_dash.enum.join(', ')}.`)
  if (heads !== undefined && !LOOK_ARGS.arrowheads.enum.includes(heads)) throw new ToolError('arrowheads is none, start, end or both.')
  const head = (on: boolean): HeadLook => ({ kind: on ? 'triangle' : 'none', width: 'med', length: 'med' })
  const line = {
    ...(outline && { fill: outline }),
    ...(width === 0 && { fill: { kind: 'none' as const } }),
    ...(width && { width: number(width, 'outline_width', 0, 1584) }),
    ...(dash && { dash }),
    ...(heads && { start: head(heads === 'start' || heads === 'both'), end: head(heads === 'end' || heads === 'both') }),
  }
  const patch: LooksPatch = {
    ...(Object.keys(line).length > 0 && { line }),
    ...(args.effects !== undefined && { effects: effectsOf(args.effects, theme) }),
  }
  // Last, as it puts its picture in the document.
  const fill = await fillArg(args, 'fill', theme, picture)
  if (fill) patch.fill = fill
  return Object.keys(patch).length ? patch : null
}

const SHAPES: Record<string, string> = {
  rectangle: 'rect',
  square: 'rect',
  'rounded rectangle': 'roundRect',
  oval: 'ellipse',
  circle: 'ellipse',
  star: 'star5',
  arrow: 'rightArrow',
}

/** The preset an agent means, by DrawingML's name for it, Office's, or a plain word. */
export function presetOf(e: { doc: { shapeOutlines(w: number, h: number): string | undefined } }, kind: string): string {
  const same = (name: string) => name.toLowerCase() === kind.trim().toLowerCase()
  const found =
    Object.entries(SHAPES).find(([word]) => same(word))?.[1] ??
    Object.keys(JSON.parse(e.doc.shapeOutlines(9, 9) ?? '{}')).find(same) ??
    [...SHAPE_GROUPS, LINES].flatMap((g) => g.shapes).find((s) => same(s.label))?.preset
  if (!found) throw new ToolError(`Writan has no shape “${kind}”. Give ${KIND}`)
  return found
}

export interface TextPatch {
  fontFamily?: string
  fontSize?: number
  bold?: boolean
  italic?: boolean
  underline?: boolean
  strikethrough?: boolean
  color?: string
  align?: 'left' | 'center' | 'right' | 'justify'
  script?: string
  highlight?: string
  lineSpacing?: number
  spaceBefore?: number
  spaceAfter?: number
}

/** What `TEXT_FORMAT`'s arguments ask for. */
export function textPatch(args: Args, theme: ThemeColors = []): TextPatch {
  const p: TextPatch = {}
  const font = str(args, 'font')
  if (font) p.fontFamily = font
  const size = num(args, 'size')
  if (size !== undefined) {
    if (size < 1 || size > 400) throw new ToolError('Give a font size in points, from 1 to 400.')
    p.fontSize = size
  }
  for (const k of ['bold', 'italic', 'underline', 'strikethrough'] as const) {
    const v = bool(args, k)
    if (v !== undefined) p[k] = v
  }
  const color = str(args, 'color')
  if (color) p.color = pickedColor(color, 'The color', theme)
  const align = str(args, 'align')
  if (align) {
    if (!['left', 'center', 'right', 'justify'].includes(align)) throw new ToolError('align is left, center, right or justify.')
    p.align = align as TextPatch['align']
  }
  const script = str(args, 'script')
  if (script) {
    if (!['super', 'sub', 'none'].includes(script)) throw new ToolError('script is super, sub or none.')
    p.script = script
  }
  const highlight = str(args, 'highlight')
  if (highlight) p.highlight = highlight.trim().toLowerCase() === 'none' ? 'none' : pickedColor(highlight, 'The highlight', theme)
  for (const [k, name, least, most] of [['lineSpacing', 'line_spacing', 0.1, 10], ['spaceBefore', 'space_before', 0, 1584], ['spaceAfter', 'space_after', 0, 1584]] as const) {
    const v = num(args, name)
    if (v !== undefined && (v < least || v > most)) throw new ToolError(`${name} is from ${least} to ${most}.`)
    if (v !== undefined) p[k] = v
  }
  return p
}
