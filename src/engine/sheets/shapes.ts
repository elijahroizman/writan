// A sheet's pictures and shapes as the engine says them (crates/office-sheets/src/view/shape_edit.rs).

import type { AltText } from '../alt'
import type { Looks, LooksPatch } from '../looks'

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

export interface ShapeView extends ShapePlace {
  is: 'picture' | 'shape' | 'line' | 'group' | 'other'
  name: string
  /** What it says, if it has text. */
  text: string
  alt: AltText
  moves: ShapeMoves
  /** The picture, if it can be cropped here, and how much is cut off each side. */
  media: string | null
  crop: [left: number, top: number, right: number, bottom: number]
  flipped: boolean
  /** Whether it has ends for an arrowhead. */
  ends: boolean
}

/** The selected shapes, with what they look like where that's alike, and the ways they can be restacked. */
export interface ShapesView {
  shapes: ShapeView[]
  looks: Looks
  /** The theme's first color, for a new line or fill. */
  accent: string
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
  /** Several, as one change. */
  | { shape: 'all'; ops: ShapeOp[] }
