// What an agent can do with what's drawn in a Word document: how text goes around it, where it is, its fill, line and
// effects, its text, and new shapes and text boxes.

import type { LooksPatch } from '../../engine/looks'
import type { ThemeColors } from '../../lib/themeColors'
import type { DrawingBox, WordEngine } from '../../engine/word/engine'
import { type Args, doc, int, num, paraRef, str, TEXT_FORMAT, type Tool, ToolError, whileOpen } from './common'
import { KIND, LOOK_ARGS, looksArg, presetOf } from './looks'
import { pictureBytes, pictureType, scaledPicture } from './pictures'

const WRAPS: Record<string, string> = { in_line: 'inline', square: 'square', tight: 'tight', above_and_below: 'topAndBottom', behind_text: 'behind', in_front_of_text: 'inFront' }
const SIDES: Record<string, string> = { both: 'bothSides', left: 'left', right: 'right', wider: 'largest' }

const PLACE = {
  wrap: { type: 'string', enum: Object.keys(WRAPS), description: 'How text goes around it. in_line: it’s in the text, like a letter.' },
  wrap_side: { type: 'string', enum: Object.keys(SIDES), description: 'Where that text goes, for square and tight.' },
  x: { type: 'number', description: 'In pixels from the page’s left edge. Not in_line.' },
  y: { type: 'number', description: 'In pixels from the page’s top edge.' },
}

/** What edit_picture takes besides a picture's size and crop. */
export const DRAWING_ARGS = {
  ...PLACE,
  part: { type: 'integer', description: 'One shape or picture in a group, from 1 at the back, for its place, size, look, kind and text.' },
  kind: { type: 'string', description: `Makes a shape another: ${KIND}` },
  text: { type: 'string', description: 'A shape’s or text box’s whole text, one paragraph per line.' },
  delete: { type: 'boolean', description: 'Takes it out, or with part, only that shape.' },
  ...LOOK_ARGS,
}

export const INSERT_SHAPE: Tool = {
  name: 'insert_shape',
  description: 'Word: adds a text box, shape or line, anchored to paragraph `paragraph`: it moves with it. It goes just below the paragraph’s first line unless x and y are given. edit_picture changes it.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      paragraph: paraRef('What it belongs to'),
      kind: { type: 'string', description: `text box (the default), ${KIND}` },
      text: { type: 'string', description: 'One paragraph per line. Not for a line.' },
      width: { type: 'number', description: 'In pixels, 96 to an inch.' },
      height: { type: 'number', description: 'In pixels. A text box grows with its text.' },
      ...PLACE,
      ...TEXT_FORMAT,
      ...LOOK_ARGS,
    },
    required: ['document', 'paragraph'],
  },
}

const EMU = 9525

/** What `WordEngine.doc.shapeInfo` says of what's selected. */
interface Drawn {
  kind: 'shape' | 'line' | 'picture' | 'group' | 'other'
  wrap: string | null
  parts: number
}

/** The theme's colors an agent can name. */
export const themeOf = (e: WordEngine) => JSON.parse(e.doc.themeColors()) as ThemeColors

const drawn = (e: WordEngine) => JSON.parse(e.doc.shapeInfo() ?? 'null') as Drawn | null

export interface Drawing {
  looks: LooksPatch | null
  wrap?: string
  side?: string
  part?: number
  preset?: string
  text?: string
  x?: number
  y?: number
  width?: number
  height?: number
}

const named = (args: Args, k: string, all: Record<string, string>) => {
  const v = str(args, k)
  if (v !== undefined && !Object.hasOwn(all, v)) throw new ToolError(`${k} is one of ${Object.keys(all).join(', ')}.`)
  return v && all[v]
}

/** What the arguments ask of a drawing, checked as far as they can be on their own. */
export async function drawingArgs(e: WordEngine, args: Args, local: boolean): Promise<Drawing> {
  const kind = str(args, 'kind')?.trim()
  const looks = await looksArg(args, async (from) => {
    const { bytes } = await whileOpen(e, pictureBytes(from, local))
    const type = pictureType(bytes)
    if (!type) throw new ToolError('That isn’t a picture Writan can put in a document.')
    const pic = await whileOpen(e, scaledPicture(bytes, type, 1500, 1500))
    const media = e.doc.addPicture(pic.bytes, pic.type)
    if (!media) throw new ToolError('The document doesn’t let that be changed.')
    return media
  }, themeOf(e))
  const out: Drawing = {
    looks,
    wrap: named(args, 'wrap', WRAPS),
    side: named(args, 'wrap_side', SIDES),
    part: int(args, 'part'),
    preset: kind === undefined || /^text ?(box)?$/i.test(kind) ? undefined : presetOf(e, kind),
    text: str(args, 'text')?.replace(/\r\n?/g, '\n'),
    x: num(args, 'x'),
    y: num(args, 'y'),
    width: num(args, 'width'),
    height: num(args, 'height'),
  }
  if ((out.width ?? 1) < 1 || (out.height ?? 1) < 1) throw new ToolError('Width and height must be at least 1 pixel.')
  if (out.wrap === 'inline' && (out.side || out.x !== undefined || out.y !== undefined)) throw new ToolError('Something in_line is where the text has it. Give another wrap for wrap_side, x or y.')
  return out
}

/** Whether they ask for more than a picture's size and crop. */
export const drawingAsked = ({ looks, wrap, side, part, preset, text, x, y }: Drawing) => !!looks || [wrap, side, part, preset, text, x, y].some((v) => v !== undefined)

/** Changes the selected drawing. `sized`: its size has been dealt with. */
export function changeDrawing(e: WordEngine, d: Drawing, sized: boolean) {
  const change = (draft: { do: string; [key: string]: unknown }, failed: string) => {
    if (!e.run<boolean>({ cmd: 'shape', draft })) throw new ToolError(failed)
  }
  const whole = drawn(e)
  if (!whole) throw new ToolError('That can’t be changed here.')
  const size = sized ? undefined : (d.width ?? d.height)
  // Checked before anything changes.
  if (d.part !== undefined) {
    if (d.wrap ?? d.side) throw new ToolError('Text goes around the whole group. Give wrap without part.')
    if (!whole.parts) throw new ToolError('That isn’t a group.')
    change({ do: 'pick', part: d.part - 1 }, `The group has ${whole.parts} shapes and pictures. part is from 1 to ${whole.parts}.`)
  }
  const now = drawn(e)!
  if (d.looks && now.kind === 'other') throw new ToolError('That has no fill, outline or effects of its own.')
  if (d.looks?.fill && (now.kind === 'picture' || now.kind === 'line')) throw new ToolError(`A ${now.kind} has no fill.`)
  if (d.preset && now.kind !== 'shape') throw new ToolError(now.kind === 'group' ? 'A group is no one shape. Give part.' : 'Only a shape can become another shape.')
  if (d.text !== undefined && now.kind !== 'shape') throw new ToolError(now.kind === 'group' ? 'Give part for the shape in the group that the text goes in.' : `A ${now.kind === 'other' ? 'chart or diagram' : now.kind} has no text here.`)
  const wrap = d.wrap ?? now.wrap ?? 'inline'
  if (d.part === undefined && wrap === 'inline' && (d.side ?? d.x ?? d.y) !== undefined) throw new ToolError('It’s in the text. Give a wrap too, like square.')

  if (d.preset) change({ do: 'change', preset: d.preset }, 'That can’t become this shape.')
  if (d.looks) change({ do: 'looks', patch: d.looks }, 'That can’t look like this.')
  if (d.wrap || d.side) change({ do: 'wrap', to: wrap, side: d.side ?? null }, 'Text can’t go around that.')
  if (d.x !== undefined || d.y !== undefined || size !== undefined) {
    const box = e.overlay.drawing
    const { image } = e.state
    if (!box && image) {
      // (A picture that's in the text now has its size from a command of its own.)
      const [w, h] = [image.widthEmu, image.heightEmu]
      const width = d.width === undefined ? (w * d.height! * EMU) / h : d.width * EMU
      const height = d.height === undefined ? (h * d.width! * EMU) / w : d.height * EMU
      return void e.run({ cmd: 'imageSize', widthEmu: Math.round(width), heightEmu: Math.round(height) })
    }
    if (!box) throw new ToolError('That can’t be moved or resized here.')
    const [page, x, y, w, h, , { picture }] = box
    let [width, height] = sized ? [w, h] : [d.width ?? w, d.height ?? h]
    if (!sized && picture && d.width === undefined) width = (w * height) / h
    if (!sized && picture && d.height === undefined) height = (h * width) / w
    const to = { x: d.x ?? x, y: d.y ?? y, w: width, h: height }
    if (d.part === undefined) e.run({ cmd: 'placeDrawing', page, ...to })
    else e.run({ cmd: 'shape', draft: { do: 'place', ...to } })
  }
}

/** Takes out the selected drawing, or one shape in a group. */
export function deleteDrawing(e: WordEngine, part?: number) {
  if (part !== undefined && !e.run<boolean>({ cmd: 'shape', draft: { do: 'pick', part: part - 1 } })) throw new ToolError(`There’s no part ${part} there.`)
  e.run({ cmd: 'delete', word: false })
}

/** Puts text in the selected shape, in place of what it has, looking as `look` says. */
export function writeInShape(e: WordEngine, text: string, look?: () => void) {
  if (!e.run<boolean>({ cmd: 'shape', draft: { do: 'text' } })) throw new ToolError('That shape can’t have text.')
  e.run({ cmd: 'selectAll' })
  e.run({ cmd: 'delete', word: false })
  for (const [i, line] of text.split('\n').entries()) {
    if (i) e.run({ cmd: 'enter' })
    if (line) e.run({ cmd: 'insertText', text: line })
  }
  if (look) {
    e.run({ cmd: 'selectAll' })
    look()
  }
  // The other tools work in the text around it.
  e.run({ cmd: 'leaveTextBox' })
}

/** Puts a new shape, or a text box, in at the caret, which leaves it selected. */
export function insertShape(e: WordEngine, d: Drawing, look?: () => void) {
  if (d.preset && /^line$|Connector/.test(d.preset) && d.text !== undefined) throw new ToolError('A line has no text.')
  if (!e.run<boolean>({ cmd: 'shape', draft: { do: 'insert', preset: d.preset ?? null, square: false } })) throw new ToolError('A shape can’t go there.')
  if (e.state.textBox) e.run({ cmd: 'leaveTextBox' })
  changeDrawing(e, { ...d, part: undefined, preset: undefined, text: undefined }, false)
  if (d.text !== undefined) writeInShape(e, d.text, look)
}

/** Where the selected drawing is and what it is, for an answer. */
export function drawingNow(e: WordEngine): string {
  const box: DrawingBox | undefined = e.overlay.drawing
  const now = drawn(e)
  if (!box || !now) return ''
  const [page, x, y, w, h] = box.map(Math.round as (v: unknown) => number)
  const group = now.parts ? `, a group of ${now.parts} (part picks one)` : ''
  return `${w} × ${h} pixels at x ${x}, y ${y} on page ${page + 1}${now.wrap === 'inline' ? ', in the text' : ''}${group}`
}
