// What the engine says of PivotTables and takes for changing them (crates/office-sheets/src/view/pivot).

export type PivotArea = 'rows' | 'columns' | 'filters' | 'values'
export type PivotForm = 'compact' | 'outline' | 'tabular'
export type PivotFunction = 'sum' | 'count' | 'average' | 'max' | 'min' | 'product' | 'countNums' | 'stdDev' | 'stdDevP' | 'var' | 'varP'

/** The values as one, among the fields of the rows or columns. */
export const VALUES = -2

/** A PivotTable (`show::PivotView` in Rust). Fields go by their place in `fields`. */
export interface PivotView {
  name: string
  sheet: number
  range: string
  /** The range or table it's made from, as someone would type it. */
  source: string
  /** Whether that's in this workbook, so it can be refreshed. */
  live: boolean
  /** Why it can't be changed, if it can't. */
  locked?: string
  fields: PivotField[]
  rows: number[]
  columns: number[]
  filters: number[]
  values: PivotValue[]
  options: PivotOptions
  here?: PivotHere
}

export interface PivotField {
  name: string
  /** What the source calls it, when that's another name. */
  source?: string
  area?: PivotArea
  numeric: boolean
  dates: boolean
  /** It's calculated from the others. */
  formula?: string
  groups?: PivotGroups
  filtered: boolean
  filter?: PivotFilter
  sort?: { down: boolean; by?: number }
  subtotals: boolean
  /** The functions of its subtotals. None means each value's own. */
  functions: PivotFunction[]
  onTop: boolean
  form: PivotForm
  repeat: boolean
  blankRows: boolean
  showEmpty: boolean
}

export interface PivotGroups {
  of: 'dates' | 'numbers' | 'items'
  units: string[]
  start: string
  end: string
  step: number
  /** Whether the start and the end follow the data. */
  auto: [boolean, boolean]
}

/** A filter by name, date or total, by the file's own word for its kind (`captionContains`, `count`…). */
export interface PivotFilter {
  kind: string
  first?: string
  second?: string
  /** The value it goes by, for one by total. */
  value?: number | null
  bottom?: boolean
}

export interface PivotValue {
  field: number
  name: string
  function: PivotFunction
  show: string
  baseField: number
  /** An item's number, `previous` or `next`. */
  baseItem: number | 'previous' | 'next'
  format: string
}

export interface PivotOptions {
  form: PivotForm
  grandRows: boolean
  grandColumns: boolean
  style: string
  rowHeaders: boolean
  columnHeaders: boolean
  rowStripes: boolean
  columnStripes: boolean
  emptyText: string
  errorText: string
  fitColumns: boolean
  refreshOnOpen: boolean
  mergeLabels: boolean
  showButtons: boolean
  showHeaders: boolean
}

/** What's under the selected cell. */
export interface PivotHere {
  kind: 'field' | 'item' | 'value' | 'total' | 'name' | 'none'
  field?: number
  item?: number
  value?: number
  /** Whether its items are folded away, when it has any. */
  folded?: boolean
  /** For a value, the field whose items it's one of, and the items across from them that it's under. */
  of?: [field: number, at: [field: number, item: number][]]
}

export interface PivotItem {
  item: number
  label: string
  on: boolean
  folded: boolean
  /** What a calculated item works out. */
  formula?: string
}

/** A button on one of its labels: a field's menu, or one that folds an item. */
export interface PivotMark {
  row: number
  col: number
  table: string
  fields?: number[]
  active?: boolean
  fold?: [field: number, item: number, folded: boolean]
}

/** A style and the colors that say what it looks like: a fill and a text color for each part. */
export interface PivotStyle {
  name: string
  header: [string | null, string | null]
  body: [string | null, string | null]
  total: [string | null, string | null]
  line: string | null
}

/** One change (`edit::PivotOp` in Rust). */
export type PivotOp = { do: string; [key: string]: unknown }

/** Why a change wasn't made. `over`: it would write over cells, and does when asked again with that. */
export interface PivotRefusal {
  error: string
  over?: boolean
}

export const IN_PIVOT = 'That’s part of a PivotTable. Change it from the PivotTable’s panel instead.'
