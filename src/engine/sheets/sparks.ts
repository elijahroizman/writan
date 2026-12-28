// Sparklines as the engine says them (crates/office-sheets/src/view/spark_edit.rs).

export type SparkKind = 'line' | 'column' | 'winLoss'
/** The points that can be marked. */
export type SparkMark = 'high' | 'low' | 'first' | 'last' | 'negative' | 'markers'
/** What has a color of its own: the line or columns, the axis, and each kind of marked point. */
export type SparkColor = 'series' | 'axis' | SparkMark
/** An end of the values' axis: each one's own, the same for the group, or a number. */
export type SparkLimit = 'own' | 'group' | number

/** A group of sparklines, which look the same. */
export interface SparkView {
  kind: SparkKind
  /** In points. */
  weight: number
  /** What an empty cell is. */
  blanks: 'gap' | 'zero' | 'span'
  /** Whether they show hidden rows and columns. */
  hidden: boolean
  axis: boolean
  min: SparkLimit
  max: SparkLimit
  marks: SparkMark[]
  /** `RRGGBB` for each. */
  colors: [SparkColor, string][]
  /** The cells they show and the ones they're in, when each is one block. */
  data: string | null
  to: string | null
  count: number
}

export type SparkPatch = Partial<Pick<SparkView, 'kind' | 'weight' | 'blanks' | 'hidden' | 'axis' | 'min' | 'max'>> & { marks?: Partial<Record<SparkMark, boolean>>; colors?: Partial<Record<SparkColor, string>> }

type On = { r0: number; c0: number; r1: number; c1: number }
/** A change to a sheet's sparklines, about the ones in `range`. */
export type SparkOp =
  | { spark: 'add'; data: string; to: string; kind: SparkKind; patch?: SparkPatch }
  | { spark: 'set'; range: On; patch: SparkPatch }
  /** What isn't said stays: each goes on showing what it does, or stays in its cell. */
  | { spark: 'move'; range: On; data?: string; to?: string }
  | { spark: 'clear'; range: On; groups?: boolean }
  | { spark: 'group'; range: On; together: boolean }
