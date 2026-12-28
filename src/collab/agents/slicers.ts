// Slicers and timelines, for an agent: adding, using, changing and deleting them, and what one is in words.

import type { SheetsEngine } from '../../engine/sheets/engine'
import type { PivotRefusal } from '../../engine/sheets/pivot'
import type { SliceOp, SlicerPatch, SlicerView } from '../../engine/sheets/slicer'
import { type Answer, type Args, bool, doc, grouped, int, num, str, type Tool, ToolError } from './common'

const LEVELS = ['years', 'quarters', 'months', 'days']

export const SLICER_TOOL: Tool = {
  name: 'edit_slicer',
  description: 'Excel: adds slicers, the buttons that filter a table or a PivotTable, or a timeline of dates, or uses, changes or deletes the one called `name`. Give only what changes.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      name: { type: 'string', description: 'The one to change, as read_document lists it.' },
      of: { type: 'string', description: 'Adds new ones, for the table or PivotTable of this name.' },
      fields: { type: 'array', items: { type: 'string' }, description: 'The columns or fields to add one each for.' },
      timeline: { type: 'boolean', description: 'Adds timelines instead, for a PivotTable’s dates.' },
      show_items: { type: ['array', 'null'], items: { type: 'string' }, description: 'The only items it leaves, or null for all.' },
      from: { type: ['string', 'null'], description: 'A timeline’s first day, like 2026-08-01, or null for all.' },
      to: { type: 'string', description: 'Its last day.' },
      caption: { type: 'string' },
      header: { type: 'boolean', description: 'Whether the caption shows.' },
      columns: { type: 'integer', description: 'Of buttons.' },
      style: { type: 'string', description: 'Like SlicerStyleLight2, SlicerStyleDark1 or TimeSlicerStyleLight3, or "" for the usual.' },
      descending: { type: 'boolean' },
      hide_empty: { type: 'boolean', description: 'Leaves out items without data.' },
      level: { type: 'string', enum: LEVELS, description: 'A timeline’s periods.' },
      pivot_tables: { type: 'array', items: { type: 'string' }, description: 'The PivotTables it filters, of those with the same data.' },
      x: { type: 'number', description: 'In pixels.' },
      y: { type: 'number', description: 'In pixels.' },
      width: { type: 'number', description: 'In pixels.' },
      height: { type: 'number', description: 'In pixels.' },
      delete: { type: 'boolean', description: 'What it filtered stays filtered.' },
    },
    required: ['document'],
  },
}

/** A sheet's slicers and timelines, a line each. */
export const describeSlicers = (e: SheetsEngine, s: number): string[] => e.slicersOf(s).map(describe)

function describe(v: SlicerView): string {
  const of = v.table ?? v.pivots.filter((p) => p.on).map((p) => p.name).join(' and ')
  const parts = [`${v.timeline ? 'timeline' : 'slicer'} “${v.name}” for ${v.field}${of ? ` of ${of}` : ''}`]
  if (v.locked) return `${parts[0]}. ${v.locked}`
  if (v.line) parts.push(v.line.from ? `shows ${v.line.from} to ${v.line.to}` : 'shows all dates', `by ${LEVELS[v.line.level]}`)
  if (v.slicer) {
    const items = (list: { label: string }[]) => `${list.slice(0, 40).map((i) => i.label).join(', ')}${list.length > 40 ? '…' : ''}`
    parts.push(v.filtered ? `shows ${items(v.slicer.items.filter((i) => i.on))} of ${items(v.slicer.items)}` : `shows all: ${items(v.slicer.items)}`)
  }
  return parts.join(', ')
}

export function editSlicer(e: SheetsEngine, args: Args): Answer {
  const said = <T,>(out: T | PivotRefusal | null): T | null => {
    if (out && typeof out === 'object' && 'error' in out) throw new ToolError(out.over ? 'The PivotTable would need cells that have something in them. Move it first with edit_pivot_table.' : out.error)
    return out as T | null
  }
  const everywhere = () => e.sheets.flatMap((_, sheet) => e.slicersOf(sheet).map((view) => ({ sheet, view })))
  const find = (name: string) => everywhere().find(({ view }) => view.name.toLowerCase() === name.toLowerCase())
  const of = str(args, 'of')?.trim()
  const asked = str(args, 'name')?.trim()
  if (of) {
    const fields = Array.isArray(args.fields) ? args.fields.map(String) : []
    if (!fields.length) throw new ToolError('Give fields, the columns to add slicers for.')
    const pivot = e.sheets.flatMap((_, s) => e.pivotsOf(s).map(([name]) => ({ on: s, pivot: name }))).find((p) => p.pivot.toLowerCase() === of.toLowerCase())
    const table = e.sheets.map((_, s) => (JSON.parse(e.doc.tables(s)) as { name: string }[]).find((t) => t.name.toLowerCase() === of.toLowerCase())?.name)
    const at = table.findIndex(Boolean)
    if (!pivot && at < 0) throw new ToolError(`There’s no table or PivotTable called “${of}”.`)
    const source = pivot ?? { table: table[at]! }
    const known = e.sliceable(source).map((f) => f[0])
    const named = fields.map((f) => known.find((k) => k.toLowerCase() === f.toLowerCase()) ?? f)
    const made = said(e.addSlicers(pivot?.on ?? at, source, named, bool(args, 'timeline') === true))
    return { text: `Added ${made?.names.map((n) => describe(find(n)!.view)).join('; ')}.` }
  }
  const there = asked ? find(asked) : undefined
  if (!there) {
    const known = everywhere().map((s) => s.view.name)
    throw new ToolError(known.length ? `Give the name of a slicer or timeline: ${known.join(', ')}. Or give of and fields to add some.` : 'This workbook has no slicers. Give of and fields to add some.')
  }
  const { sheet, view } = there
  const ops: SliceOp[] = []
  if (bool(args, 'delete')) ops.push({ do: 'remove' })
  if (args.show_items !== undefined) {
    if (!view.slicer) throw new ToolError('A timeline has no items. Give from and to.')
    const items = view.slicer.items
    if (args.show_items !== null && !Array.isArray(args.show_items)) throw new ToolError('show_items is a list, or null for all.')
    const keys = (args.show_items as unknown[] | null)?.map((label) => {
      const item = items.find((i) => i.label.toLowerCase() === String(label).trim().toLowerCase())
      if (!item) throw new ToolError(`It has no item “${String(label)}”. It has ${items.slice(0, 40).map((i) => i.label).join(', ')}.`)
      return item.key
    })
    ops.push({ do: 'pick', keys: keys?.length ? keys : null })
  }
  if (args.from !== undefined) {
    if (!view.line) throw new ToolError('Only a timeline goes from one day to another. Give show_items.')
    const [from, to] = [args.from === null ? null : str(args, 'from')!, str(args, 'to')]
    if (from !== null && !to) throw new ToolError('Give to, the last day.')
    ops.push({ do: 'range', from, to: from === null ? null : to! })
  }
  const patch: SlicerPatch = {
    caption: str(args, 'caption'),
    header: bool(args, 'header'),
    columns: int(args, 'columns'),
    style: str(args, 'style'),
    descending: bool(args, 'descending'),
    hideEmpty: bool(args, 'hide_empty'),
  }
  if (patch.style && !e.slicerStyles(view.timeline).some((s) => s.name === patch.style)) throw new ToolError(`There’s no style “${patch.style}”. They’re ${e.slicerStyles(view.timeline).map((s) => s.name).join(', ')}.`)
  const level = str(args, 'level')
  if (level !== undefined) {
    if (!LEVELS.includes(level)) throw new ToolError(`level is ${LEVELS.join(', ')}.`)
    patch.level = LEVELS.indexOf(level)
  }
  if (Object.values(patch).some((v) => v !== undefined)) ops.push({ do: 'set', patch })
  if (Array.isArray(args.pivot_tables)) {
    const wanted = args.pivot_tables.map((n) => String(n).toLowerCase())
    const unknown = wanted.find((n) => !view.pivots.some((p) => p.name.toLowerCase() === n))
    if (unknown) throw new ToolError(`“${unknown}” doesn’t have the same data. These do: ${view.pivots.map((p) => p.name).join(', ')}.`)
    // The new ones first, since it always has to have one.
    const changed = view.pivots.filter((p) => p.on !== wanted.includes(p.name.toLowerCase())).sort((a, b) => Number(a.on) - Number(b.on))
    ops.push(...changed.map((p): SliceOp => ({ do: 'connect', sheet: p.sheet, pivot: p.name, on: !p.on })))
  }
  const box = ['x', 'y', 'width', 'height'].map((k) => num(args, k))
  if (box.some((v) => v !== undefined)) {
    const now = e.picturesOf(sheet).find((p) => p.slicer === view.name)!
    ops.push({ do: 'place', x: box[0] ?? now.x, y: box[1] ?? now.y, w: box[2] ?? now.w, h: box[3] ?? now.h })
  }
  if (!ops.length) throw new ToolError('Give what to change.')
  const before = e.editRevision
  try {
    grouped(e, () => ops.forEach((op) => said(e.changeSlicer(sheet, view.name, op))))
  } catch (err) {
    // None of it, so the agent can put it right and ask again.
    if (e.editRevision !== before) e.run({ cmd: 'undo' })
    throw err
  }
  const now = find(view.name)
  return { text: now ? `Now: ${describe(now.view)}.` : `Deleted “${view.name}”.` }
}
