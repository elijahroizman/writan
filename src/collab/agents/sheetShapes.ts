// Pictures and shapes on a sheet, for an agent: listing them, adding a picture and changing them.

import { columnName, type SheetsEngine } from '../../engine/sheets/engine'
import type { ShapeMoves, ShapeOp, ShapeView } from '../../engine/sheets/shapes'
import { ALT, altArg, altNow, type Answer, type Args, bool, BOX, doc, int, need, num, str, type Tool, ToolError } from './common'
import { LOOK_ARGS, looksArg } from './looks'

const MOVES: Record<string, ShapeMoves> = { 'move and size': 'withCells', move: 'butKeepsSize', stay: 'not' }
const LAYERS = ['front', 'forward', 'backward', 'back'] as const
const SIDES = ['left', 'top', 'right', 'bottom'] as const
const KINDS = { picture: 'picture', shape: 'shape', line: 'line', group: 'group', other: 'object' }

export const SHAPE_TOOL: Tool = {
  name: 'edit_sheet_shape',
  description: 'Excel: moves, resizes, turns, restacks, crops, restyles or deletes a picture or shape on a sheet, or sets its alt text. Give only what changes.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      sheet: { type: 'string', description: 'Default: the first sheet.' },
      shape: { type: 'integer', description: 'Its id, as read_document gives it.' },
      cell: { type: 'string', description: 'The cell its top left corner goes in, instead of x and y.' },
      ...BOX,
      rotation: { type: 'number', description: 'Degrees clockwise.' },
      flip_horizontal: { type: 'boolean', description: 'Mirrors it left to right.' },
      flip_vertical: { type: 'boolean', description: 'Mirrors it top to bottom.' },
      layer: { type: 'string', enum: [...LAYERS] },
      with_cells: { type: 'string', enum: Object.keys(MOVES), description: 'What it does as the cells under it move and change size.' },
      crop: { type: 'object', description: 'Of a picture: the share of it cut off each side, 0 to under 1.', properties: Object.fromEntries(SIDES.map((s) => [s, { type: 'number' }])) },
      ...LOOK_ARGS,
      ...ALT,
      delete: { type: 'boolean' },
    },
    required: ['document', 'shape'],
  },
}

/** The shapes on a sheet that can be changed, back to front. */
function shapesOn(e: SheetsEngine, sheet: number): ShapeView[] {
  const ids = e.picturesOf(sheet).flatMap((p) => p.id || [])
  return e.shapesView(ids, sheet)?.shapes ?? []
}

const px = Math.round

function describe(e: SheetsEngine, sheet: number, s: ShapeView): string {
  const g = e.geometryOf(sheet)
  const at = `${columnName(g.colAt(s.x))}${g.rowAt(s.y) + 1}`
  const parts = [`${KINDS[s.is]} ${s.id}${s.name ? ` “${s.name}”` : ''} at ${at} (${px(s.x)}, ${px(s.y)}), ${px(s.w)} × ${px(s.h)} pixels`]
  if (s.text) parts.push(`says “${s.text.length > 80 ? `${s.text.slice(0, 80)}…` : s.text}”`)
  if (px(s.rot)) parts.push(`turned ${px(s.rot)}°`)
  if (s.crop.some(Boolean)) parts.push(`cropped ${s.crop.map((c) => `${px(c * 100)}%`).join(' ')}`)
  const alt = altNow(s.alt)
  if (alt) parts.push(alt)
  return parts.join(', ')
}

/** A sheet's pictures and shapes, a line each. */
export const describeShapes = (e: SheetsEngine, sheet: number) => shapesOn(e, sheet).map((s) => describe(e, sheet, s))

const change = (e: SheetsEngine, sheet: number, op: ShapeOp) => {
  const out = e.changeShapes(op, sheet)
  if (out && 'error' in out) throw new ToolError(out.error)
  return out
}

/** Where a box goes: at a cell's corner, or in pixels. */
function corner(e: SheetsEngine, sheet: number, args: Args, cellAt: (text: string) => { r0: number; c0: number }): [x: number | undefined, y: number | undefined] {
  const cell = str(args, 'cell')
  if (cell === undefined) return [num(args, 'x'), num(args, 'y')]
  const g = e.geometryOf(sheet)
  const { r0, c0 } = cellAt(cell)
  return [g.x(c0), g.y(r0)]
}

/** Puts in a picture that's `media`, `size` pixels unless the arguments say. */
export function addSheetPicture(e: SheetsEngine, args: Args, sheet: number, pic: { media: string; width: number; height: number }, cellAt: (text: string) => { r0: number; c0: number }): Answer {
  const [w, h] = [num(args, 'width'), num(args, 'height')]
  const width = Math.max(1, w ?? (h !== undefined ? (h * pic.width) / pic.height : pic.width))
  const height = Math.max(1, h ?? (w !== undefined ? (w * pic.height) / pic.width : pic.height))
  const [x = 0, y = 0] = corner(e, sheet, args, cellAt)
  const alt = altArg(args, { text: '', decorative: false })
  const out = change(e, sheet, { shape: 'picture', media: pic.media, name: str(args, 'name') ?? '', x, y, w: width, h: height, alt })
  const id = out && 'id' in out ? out.id : 0
  const made = shapesOn(e, sheet).find((s) => s.id === id)
  if (!made) throw new ToolError('The picture couldn’t be put in.')
  return { text: `Added ${describe(e, sheet, made)}.` }
}

export async function editSheetShape(e: SheetsEngine, args: Args, sheet: number, cellAt: (text: string) => { r0: number; c0: number }, picture: (from: Args) => Promise<string>): Promise<Answer> {
  const id = need(int(args, 'shape'), 'the shape’s id')
  const there = () => shapesOn(e, sheet).find((s) => s.id === id)
  const was = there()
  if (!was) throw new ToolError(`There’s no shape ${id} on “${e.sheets[sheet].name}”. read_document lists them.`)
  if (bool(args, 'delete')) {
    change(e, sheet, { shape: 'delete', ids: [id] })
    return { text: `Deleted the ${KINDS[was.is]}.` }
  }
  const ops: ShapeOp[] = []
  const layer = str(args, 'layer') as (typeof LAYERS)[number] | undefined
  if (layer !== undefined && !LAYERS.includes(layer)) throw new ToolError(`layer is ${LAYERS.join(', ')}.`)
  const goes = str(args, 'with_cells')
  if (goes !== undefined && !MOVES[goes]) throw new ToolError(`with_cells is ${Object.keys(MOVES).join(', ')}.`)

  const [x, y] = corner(e, sheet, args, cellAt)
  const [w, h, rot] = [num(args, 'width'), num(args, 'height'), num(args, 'rotation')]
  // A picture given one side keeps its proportions.
  const keep = was.is === 'picture' && was.w > 0 && was.h > 0
  const to = { id, x: x ?? was.x, y: y ?? was.y, w: w ?? (keep && h !== undefined ? (was.w * h) / was.h : was.w), h: h ?? (keep && w !== undefined ? (was.h * w) / was.w : was.h) }
  const crop = args.crop as Record<string, unknown> | undefined
  if (crop !== undefined) {
    if (!was.media) throw new ToolError('Only a picture that isn’t turned or mirrored can be cropped.')
    const sides = SIDES.map((s, i) => num(crop as Args, s) ?? was.crop[i]) as ShapeView['crop']
    if (sides.some((s) => s < 0) || sides[0] + sides[2] >= 1 || sides[1] + sides[3] >= 1) throw new ToolError('Each side of crop is a share from 0 to under 1, and some of the picture has to be left.')
    // What's left keeps its size, unless the call says another.
    const [full, high] = [was.w / (1 - was.crop[0] - was.crop[2]), was.h / (1 - was.crop[1] - was.crop[3])]
    const box = { w: w ?? full * (1 - sides[0] - sides[2]), h: h ?? high * (1 - sides[1] - sides[3]) }
    ops.push({ shape: 'crop', crop: sides, to: { ...to, ...box } })
    if (rot !== undefined) ops.push({ shape: 'place', places: [{ ...to, ...box, rot }] })
  } else if ([x, y, w, h, rot].some((v) => v !== undefined)) ops.push({ shape: 'place', places: [{ ...to, rot }] })
  if (bool(args, 'flip_horizontal')) ops.push({ shape: 'flip', ids: [id], horizontal: true })
  if (bool(args, 'flip_vertical')) ops.push({ shape: 'flip', ids: [id], horizontal: false })
  if (layer) ops.push({ shape: 'restack', ids: [id], how: layer })
  const alt = altArg(args, was.alt)
  const looks = await looksArg(args, picture)
  if (alt || looks || goes) ops.push({ shape: 'set', ids: [id], patch: { ...(alt && { alt }), ...(looks && { looks }), ...(goes && { moves: MOVES[goes] }) } })
  if (!ops.length) throw new ToolError('Give what to change.')
  change(e, sheet, { shape: 'all', ops })
  const now = there()
  return { text: now ? `Changed ${describe(e, sheet, now)}.` : 'Changed it.' }
}
