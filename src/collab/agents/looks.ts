// Fills, lines and effects as agents give them, for the shapes of any document: a color, or an object for more.

import { BEVELS, LIGHTS, MATERIALS, PATTERNS, REFLECTIONS, ROTATIONS, SHADOWS, UNTURNED, withOpacity } from '../../editors/shapes/looks'
import type { EffectsLook, FillLook, GradientLook, HeadLook, LooksPatch, SolidLook } from '../../engine/looks'
import { type Args, hexColor, num, str, ToolError } from './common'

const FILL =
  'A color like "#1F4E79", or "#1F4E7980" to see through it, or "none". Or {"gradient": ["#1F4E79", "#FFFFFF"], "angle": 90}, with "type": "radial" for one from the center and "at": [0, 100] for where the colors are. Or {"pattern": "wdUpDiag", "color": "#1F4E79", "behind": "#FFFFFF"}'

export const LOOK_ARGS = {
  fill: { type: ['string', 'object'], description: `${FILL}. Or {"picture": {"path", "url" or "data"}}, with "tile": true to repeat it and "opacity" in percent.` },
  outline: { type: ['string', 'object'], description: 'A color or gradient, as for fill, or "none".' },
  outline_width: { type: 'number', description: 'In points.' },
  outline_dash: { type: 'string', enum: ['solid', 'sysDot', 'sysDash', 'dash', 'dashDot', 'lgDash', 'lgDashDot', 'lgDashDotDot'] },
  arrowheads: { type: 'string', enum: ['none', 'start', 'end', 'both'], description: 'For a line.' },
  effects: {
    type: 'object',
    description:
      'Only what changes, and "none" takes one away. shadow: where it falls, like "bottom right", "inside: top", "perspective: below" or "all around", or {"color": "#00000066", "blur": 4, "distance": 3, "angle": 45}. glow: {"color", "size"}. soft_edges: points. reflection: "tight, touching", "half, 4 pt away", "full, touching"….',
    properties: { shadow: { type: ['string', 'object'] }, glow: { type: ['string', 'object'] }, soft_edges: { type: 'number' }, reflection: { type: 'string' } },
  },
  solid: {
    type: ['string', 'object'],
    description:
      'Three dimensions, only what changes, or "none" for flat. bevel: like "round", "angle" or "soft round", or {"kind", "width", "height"} in points, or "none". back_bevel: the same for its back, which shows once it’s turned. rotation: like "isometric: left down", "perspective: relaxed" or "oblique: top right", or [x, y, z] in degrees, or "none". depth and contour: points, with depth_color and contour_color. material: like "metal" or "clear". light: like "soft" or "harsh".',
  },
}

const BACKGROUND = { ...LOOK_ARGS.fill, description: `${LOOK_ARGS.fill.description} "none" gives back what it would have.` }
export { BACKGROUND as BACKGROUND_ARG }

const object = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)

/** `#RRGGBB`, or `#RRGGBBAA` for one that's partly clear. */
function tint(v: unknown, what: string): string {
  const clear = /^(#?[0-9a-f]{6})([0-9a-f]{2})$/i.exec(String(v).trim())
  return `#${hexColor(clear ? clear[1] : String(v), what)}${clear && clear[2].toLowerCase() !== 'ff' ? clear[2] : ''}`.toUpperCase()
}

function number(v: unknown, what: string, least: number, most: number): number {
  if (typeof v !== 'number' || !Number.isFinite(v) || v < least || v > most) throw new ToolError(`${what} is a number from ${least} to ${most}.`)
  return v
}

function gradient(v: Record<string, unknown>, what: string): GradientLook {
  const colors = v.gradient
  if (!Array.isArray(colors) || colors.length < 2 || colors.length > 10) throw new ToolError(`${what}’s gradient is a list of 2 to 10 colors.`)
  const at = v.at ?? colors.map((_, i) => Math.round((i / (colors.length - 1)) * 100))
  if (!Array.isArray(at) || at.length !== colors.length) throw new ToolError(`${what}’s at has a place for each color, from 0 to 100.`)
  const types: Record<string, GradientLook['path']> = { linear: undefined, radial: 'circle', rectangular: 'rect', path: 'shape' }
  const type = String(v.type ?? 'linear')
  if (!Object.hasOwn(types, type)) throw new ToolError(`${what}’s type is ${Object.keys(types).join(', ')}.`)
  const stops = colors.map((c, i): [number, string] => [number(at[i], 'Each place in at', 0, 100), tint(c, what)])
  return { kind: 'gradient', stops, path: types[type], angle: number(v.angle ?? 0, 'angle', -360, 360), from: 'center', turns: true }
}

/** A fill an agent gave. `picture` adds its picture to the document, and gives its media id. */
async function fillOf(v: unknown, what: string, picture?: (from: Args) => Promise<string>): Promise<FillLook> {
  if (typeof v === 'string') return v.trim().toLowerCase() === 'none' ? { kind: 'none' } : { kind: 'color', hex: tint(v, what) }
  if (object(v) && v.gradient !== undefined) return gradient(v, what)
  if (object(v) && v.pattern !== undefined && picture) {
    const preset = PATTERNS.find((p) => p.value === v.pattern || p.label.toLowerCase() === String(v.pattern).toLowerCase())?.value
    if (!preset) throw new ToolError(`There’s no pattern “${String(v.pattern)}”. They are ${PATTERNS.map((p) => p.value).join(', ')}.`)
    return { kind: 'pattern', preset, fore: tint(v.color ?? '#000000', what), back: tint(v.behind ?? '#FFFFFF', what) }
  }
  if (object(v) && object(v.picture) && picture) {
    const alpha = number(v.opacity ?? 100, 'opacity', 0, 100)
    const tile = v.tile ? { x: 0, y: 0, width: 100, height: 100, align: 'tl', flip: 'none' as const } : undefined
    return { kind: 'picture', media: await picture(v.picture as Args), alpha, offsets: [0, 0, 0, 0], tile, turns: true }
  }
  throw new ToolError(`${what} isn’t a fill. Give ${picture ? LOOK_ARGS.fill.description : LOOK_ARGS.outline.description}`)
}

export const fillArg = (args: Args, name: string, picture?: (from: Args) => Promise<string>) => (args[name] === undefined ? undefined : fillOf(args[name], name, picture))

function effectsOf(v: unknown): Partial<EffectsLook> {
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
      out.shadow = { ...plain, color: color === undefined ? plain.color : tint(color, 'The shadow'), blur: number(blur ?? plain.blur, 'blur', 0, 200), distance: number(distance ?? plain.distance, 'distance', 0, 200), angle: (number(angle ?? plain.angle, 'angle', -360, 360) + 360) % 360 }
    } else out.shadow = named(SHADOWS, v.shadow, 'shadow')
  }
  if (v.glow !== undefined) {
    if (!none(v.glow) && !object(v.glow)) throw new ToolError('glow is {"color", "size"}, or "none".')
    const glow = v.glow as { color?: unknown; size?: unknown } | null
    out.glow = none(v.glow) ? null : { color: glow?.color === undefined ? withOpacity('#FFC000', 40) : tint(glow.color, 'The glow'), size: number(glow?.size ?? 8, 'size', 0, 200) }
  }
  if (v.soft_edges !== undefined) out.soft = none(v.soft_edges) ? null : number(v.soft_edges, 'soft_edges', 0, 200) || null
  if (v.reflection !== undefined) out.reflection = none(v.reflection) ? null : named(REFLECTIONS, v.reflection, 'reflection')
  if (!Object.keys(out).length) throw new ToolError('effects has shadow, glow, soft_edges or reflection.')
  return out
}

function solidOf(v: unknown): Partial<SolidLook> {
  const flat: Partial<SolidLook> = { ...UNTURNED, bevel: null, bottom: null, depth: 0, depthColor: null, contour: 0, contourColor: null, material: 'warmMatte', light: 'threePt', lightAngle: 0 }
  if (typeof v === 'string' && v.trim().toLowerCase() === 'none') return flat
  if (!object(v)) throw new ToolError('solid is an object with bevel, back_bevel, rotation, depth, contour, material or light, or "none".')
  const pick = (all: { value: string; label: string }[], x: unknown, what: string) => {
    const found = all.find((o) => [o.value, o.label].some((n) => n.toLowerCase() === String(x).trim().toLowerCase()))
    if (!found) throw new ToolError(`There’s no ${what} “${String(x)}”. They are ${all.map((o) => o.label.toLowerCase()).join('; ')}.`)
    return found.value
  }
  const none = (x: unknown) => x === null || (typeof x === 'string' && x.trim().toLowerCase() === 'none')
  const out: Partial<SolidLook> = {}
  const bevelOf = (x: unknown) => {
    const b: Record<string, unknown> = object(x) ? x : { kind: x }
    return none(x) ? null : { kind: pick(BEVELS, b.kind ?? 'circle', 'bevel'), width: number(b.width ?? 6, 'width', 0.1, 1584), height: number(b.height ?? 6, 'height', 0.1, 1584) }
  }
  if (v.bevel !== undefined) out.bevel = bevelOf(v.bevel)
  if (v.back_bevel !== undefined) out.bottom = bevelOf(v.back_bevel)
  if (none(v.rotation) && v.rotation !== undefined) Object.assign(out, UNTURNED)
  else if (Array.isArray(v.rotation)) {
    if (v.rotation.length !== 3) throw new ToolError('rotation is [x, y, z] in degrees.')
    out.rotation = v.rotation.map((a) => (number(a, 'Each angle', -360, 360) + 360) % 360) as SolidLook['rotation']
  } else if (v.rotation !== undefined) {
    const camera = pick(ROTATIONS.map((r) => ({ value: r.camera, label: r.label })), v.rotation, 'rotation')
    Object.assign(out, { camera, rotation: ROTATIONS.find((r) => r.camera === camera)!.rotation, lens: 45 })
  }
  if (v.depth !== undefined) out.depth = number(v.depth, 'depth', 0, 1584)
  if (v.depth_color !== undefined) out.depthColor = none(v.depth_color) ? null : tint(v.depth_color, 'depth_color')
  if (v.contour !== undefined) out.contour = number(v.contour, 'contour', 0, 1584)
  if (v.contour_color !== undefined) out.contourColor = none(v.contour_color) ? null : tint(v.contour_color, 'contour_color')
  if (v.material !== undefined) out.material = pick(MATERIALS, v.material, 'material')
  if (v.light !== undefined) out.light = pick(LIGHTS, v.light, 'light')
  if (!Object.keys(out).length) throw new ToolError('solid has bevel, back_bevel, rotation, depth, contour, material or light.')
  return out
}

/** The look an agent asked for, all of it checked; null when it asked for none. */
export async function looksArg(args: Args, picture: (from: Args) => Promise<string>): Promise<LooksPatch | null> {
  const outline = await fillArg(args, 'outline')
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
    ...(args.effects !== undefined && { effects: effectsOf(args.effects) }),
    ...(args.solid !== undefined && { solid: solidOf(args.solid) }),
  }
  // Last, as it puts its picture in the document.
  const fill = await fillArg(args, 'fill', picture)
  if (fill) patch.fill = fill
  return Object.keys(patch).length ? patch : null
}
