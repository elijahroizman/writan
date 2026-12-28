// What the engine says of slicers and timelines and takes for changing them (crates/office-sheets/src/view/slicers).

/** One on a sheet (`ask::SlicerView` in Rust). */
export interface SlicerView {
  name: string
  timeline: boolean
  caption: string
  /** The table it filters, if it's a table's. */
  table?: string
  field: string
  /** The PivotTables with its data, and whether it filters each. */
  pivots: { sheet: number; name: string; on: boolean }[]
  /** Why it can't be used, if it can't. */
  locked?: string
  filtered: boolean
  header: boolean
  style: string
  /** How far it's scrolled, in rows of buttons or periods, and how far it can be. */
  first: number
  past: number
  slicer?: {
    columns: number
    rowHeight: number
    descending: boolean
    dataFirst: boolean
    hideEmpty: boolean
    items: { key: string; label: string; on: boolean; data: boolean }[]
    /** The buttons that show: each one's place in `items`, and its box in the slicer. */
    buttons: [item: number, x: number, y: number, w: number, h: number][]
  }
  line?: {
    /** Years, quarters, months or days: 0 to 3. */
    level: number
    from?: string
    to?: string
    label: boolean
    levelLabel: boolean
    scrollbar: boolean
    /** The periods that show: the box of each, its name, its first day and its last, and whether it's picked. */
    periods: [x: number, y: number, w: number, h: number, name: string, from: string, to: string, on: boolean][]
  }
}

/** One change (`edit::SliceOp` in Rust). */
export type SliceOp =
  | { do: 'pick'; keys: string[] | null }
  | { do: 'range'; from: string | null; to: string | null }
  | { do: 'set'; patch: SlicerPatch }
  | { do: 'place'; x: number; y: number; w: number; h: number }
  | { do: 'connect'; sheet: number; pivot: string; on: boolean }
  | { do: 'remove' }

export interface SlicerPatch {
  caption?: string
  header?: boolean
  style?: string
  columns?: number
  rowHeight?: number
  descending?: boolean
  dataFirst?: boolean
  hideEmpty?: boolean
  level?: number
  label?: boolean
  levelLabel?: boolean
  scrollbar?: boolean
}

/** What to make slicers of. */
export type SliceOf = { table: string } | { on: number; pivot: string }

/** A style: the fill, text color and line of what's picked and what isn't. */
export interface SlicerStyle {
  name: string
  on: [string | null, string, string | null]
  off: [string | null, string, string | null]
  line: string | null
}

/** What's picked after a click on an item. Null for all of them. */
export function picks(view: SlicerView, key: string, how: 'only' | 'toggle' | 'to', from: string | null): string[] | null {
  const items = view.slicer?.items ?? []
  const on = items.filter((i) => i.on).map((i) => i.key)
  if (how === 'only') return [key]
  if (how === 'to') {
    const [a, b] = [items.findIndex((i) => i.key === (from ?? key)), items.findIndex((i) => i.key === key)]
    return items.slice(Math.min(a, b), Math.max(a, b) + 1).map((i) => i.key)
  }
  const now = on.includes(key) ? on.filter((k) => k !== key) : [...on, key]
  // Something has to show, so without any it's all of them.
  return now.length && now.length < items.length ? now : null
}
