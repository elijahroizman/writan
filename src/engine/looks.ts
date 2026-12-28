// What a shape is filled with, its line and its effects, as the engines give and take them (`drawing::look` in
// Rust). Colors are `#RRGGBB`, or `#RRGGBBAA` when they're partly clear, sizes points and shares percent.

export interface GradientLook {
  kind: 'gradient'
  /** Each color, and how far along it is. */
  stops: [at: number, hex: string][]
  /** What it goes out in. Without one it goes straight across, at `angle` clockwise from left to right. */
  path?: 'circle' | 'rect' | 'shape'
  angle: number
  /** Where one that goes out starts. */
  from: 'center' | 'tl' | 'tr' | 'bl' | 'br'
  /** Whether it turns with the shape. */
  turns: boolean
}

export interface TileLook {
  x: number
  y: number
  width: number
  height: number
  /** Where the first one goes: `tl`, `t`, `ctr`… */
  align: string
  flip: 'none' | 'x' | 'y' | 'xy'
}

export interface PictureLook {
  kind: 'picture'
  media: string
  alpha: number
  /** How far the picture's sides are from the box's, when it isn't tiled. */
  offsets: [left: number, top: number, right: number, bottom: number]
  tile?: TileLook
  turns: boolean
}

export type FillLook = { kind: 'none' } | { kind: 'color'; hex: string } | GradientLook | { kind: 'pattern'; preset: string; fore: string; back: string } | PictureLook

export interface HeadLook {
  kind: 'none' | 'triangle' | 'arrow' | 'stealth' | 'diamond' | 'oval'
  width: 'sm' | 'med' | 'lg'
  length: 'sm' | 'med' | 'lg'
}

export interface LineLook {
  fill: FillLook
  width: number
  /** `solid`, or one of DrawingML's dashes. */
  dash: string
  start: HeadLook
  end: HeadLook
}

export interface ShadowLook {
  inner: boolean
  color: string
  blur: number
  distance: number
  angle: number
  scale: [across: number, down: number]
  lean: [number, number]
  /** The point of the shape it stays at: `tl`, `t`, `ctr`… */
  align: string
  turns: boolean
}

export interface ReflectionLook {
  alpha: number
  size: number
  blur: number
  distance: number
}

export interface EffectsLook {
  shadow: ShadowLook | null
  glow: { color: string; size: number } | null
  soft: number | null
  reflection: ReflectionLook | null
}

export interface BevelLook {
  kind: string
  width: number
  height: number
}

/** How a shape looks in three dimensions. */
export interface SolidLook {
  bevel: BevelLook | null
  /** The bevel of its back. */
  bottom: BevelLook | null
  /** Where it's seen from, and how far that's turned about the x, y and z axes. */
  camera: string
  rotation: [x: number, y: number, z: number]
  /** How wide a camera with perspective sees: the more, the stronger the perspective. */
  lens: number
  depth: number
  depthColor: string | null
  contour: number
  contourColor: string | null
  material: string
  light: string
  lightAngle: number
}

/** What's selected looks like: null for what it can't have, or doesn't have alike. */
export interface Looks {
  fill: FillLook | null
  line: LineLook | null
  effects: EffectsLook | null
  solid: SolidLook | null
}

/** All of a fill, and what's different about a line and effects. */
export interface LooksPatch {
  fill?: FillLook
  line?: Partial<LineLook>
  effects?: Partial<EffectsLook>
  solid?: Partial<SolidLook>
}
