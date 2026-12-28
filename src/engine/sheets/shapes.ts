// A sheet's pictures and shapes as the engine says them (crates/office-sheets/src/view/shape_edit.rs).

import type { AltText } from '../alt'
import type { Looks, LooksPatch } from '../looks'
import type { TextKeyCommand } from '../textKeys'

/** How something goes with the cells under it. */
export type ShapeMoves = 'withCells' | 'butKeepsSize' | 'not'
export type Restack = 'front' | 'forward' | 'backward' | 'back'

/** Where a shape is, in the sheet's pixels before it's turned, and by how many degrees it is. */
export interface ShapePlace {
  id: number
  x: number
  y: number
  w: number
  h: number
  rot: number
}

export interface ShapeTextLook {
  fontFamily: string | null
  fontSize: number | null
  bold: boolean
  italic: boolean
  underline: boolean
  strikethrough: boolean
  color: string | null
  align: 'left' | 'center' | 'right' | 'justify'
}

/** Someone's place in a shape's text: a paragraph, and how far into it. */
export interface HeldText {
  id: number
  anchor: [path: number[], offset: number]
  focus: [path: number[], offset: number]
}

/** Where someone writes in a shape, in its box's pixels before it's turned. */
export interface Writing {
  held: HeldText
  overlay: { x: number; y: number; w: number; h: number; rot: number; caret?: [x: number, y: number, h: number]; rects: [x: number, y: number, w: number, h: number][] } | null
  /** The selected text. */
  copied: string
}

export type TextAct =
  | TextKeyCommand
  | { cmd: 'beginEdit'; at: [x: number, y: number] | null }
  | { cmd: 'textClick'; x: number; y: number; extend: boolean; count: number }
  | { cmd: 'textDrag'; x: number; y: number }
  | { cmd: 'insertText'; text: string }
  | { cmd: 'textStyle'; patch: Partial<ShapeTextLook> }
  | { cmd: 'look' }

export interface ShapeView extends ShapePlace {
  is: 'picture' | 'shape' | 'textBox' | 'line' | 'group' | 'other'
  /** Which of DrawingML's shapes it is, unless its outline is its own. */
  preset?: string
  name: string
  /** What it says, if it has text. */
  text: string
  /** How its text looks, if it can have any. */
  textLook?: ShapeTextLook
  alt: AltText
  moves: ShapeMoves
  /** The picture, if it can be cropped here, and how much is cut off each side. */
  media: string | null
  crop: [left: number, top: number, right: number, bottom: number]
  flipped: boolean
  /** The same across and down. */
  mirrored: [across: boolean, down: boolean]
  /** Whether it has ends for an arrowhead. */
  ends: boolean
}

/** The selected shapes, with what they look like where that's alike, and the ways they can be restacked. */
export interface ShapesView {
  shapes: ShapeView[]
  looks: Looks
  /** The theme's first color, for a new line or fill. */
  accent: string
  /** Where the handles that change the one selected are, in its box before it's mirrored and turned. */
  handles: [x: number, y: number][]
  restack: Restack[]
}

export type ShapeOp =
  | { shape: 'set'; ids: number[]; patch: { looks?: LooksPatch; alt?: AltText; moves?: ShapeMoves } }
  | { shape: 'place'; places: (Omit<ShapePlace, 'rot'> & { rot?: number })[] }
  | { shape: 'flip'; ids: number[]; horizontal: boolean }
  | { shape: 'restack'; ids: number[]; how: Restack }
  | { shape: 'delete'; ids: number[] }
  | { shape: 'crop'; crop: ShapeView['crop']; to: Omit<ShapePlace, 'rot'> }
  | { shape: 'picture'; media: string; name: string; x: number; y: number; w: number; h: number; alt?: AltText }
  /** A new shape, or without `preset` a text box. `ends` are the ends of a line with an arrowhead. */
  | { shape: 'new'; preset?: string; ends?: [boolean, boolean]; x: number; y: number; w: number; h: number; text?: string; style?: Partial<ShapeTextLook>; patch?: { looks?: LooksPatch; alt?: AltText } }
  | { shape: 'preset'; ids: number[]; preset: string }
  | { shape: 'adjust'; id: number; values: [name: string, value: number][] }
  /** The new one's number, or those of what was in it, are the answer's `ids`. */
  | { shape: 'group' | 'ungroup'; ids: number[] }
  /** How all their text looks, or what one says. */
  | { shape: 'text'; ids: number[]; patch: Partial<ShapeTextLook>; says?: string }
  | { shape: 'paste'; shapes: string; x: number; y: number }
  /** Several, as one change. */
  | { shape: 'all'; ops: ShapeOp[] }
