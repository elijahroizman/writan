// PivotTables, for an agent: making, changing, refreshing and deleting them, and what one holds in words.

import type { SheetsEngine } from '../../engine/sheets/engine'
import { type PivotArea, type PivotOp, type PivotRefusal, type PivotView, VALUES } from '../../engine/sheets/pivot'
import { type Answer, type Args, bool, doc, grouped, need, num, str, type Tool, ToolError } from './common'

const FUNCTIONS = ['sum', 'count', 'average', 'max', 'min', 'product', 'countNums', 'stdDev', 'stdDevP', 'var', 'varP']
const SHOW = ['normal', 'percentOfTotal', 'percentOfCol', 'percentOfRow', 'percent', 'percentOfParentRow', 'percentOfParentCol', 'percentOfParent', 'difference', 'percentDiff', 'runTotal', 'percentOfRunningTotal', 'rankAscending', 'rankDescending', 'index']
const UNITS = ['years', 'quarters', 'months', 'days', 'hours', 'minutes', 'seconds']
/** Values as one, among the rows or columns. */
const ALL_VALUES = 'Values'
const names = (description: string) => ({ type: 'array', items: { type: 'string' }, description })

export const PIVOT_TOOL: Tool = {
  name: 'edit_pivot_table',
  description: 'Excel: makes a PivotTable from `source`, or changes the one called `name`: its fields, sorting, filters, grouping, layout and style. Give only what changes. Returns what it holds now.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      name: { type: 'string', description: 'The one to change, as read_document lists it. For a new one, its name.' },
      source: { type: 'string', description: 'Makes a new one of a list with a header row: a range like "Orders!A1:F90", or a table’s name.' },
      to: { type: 'string', description: 'Where a new one goes, or where to move it, like "Report!A3". Default: a new sheet.' },
      new_source: { type: 'string', description: 'Another range or table for one that’s there.' },
      rows: names('The fields down the side, outermost first, in place of those there. "Values" is where several values go.'),
      columns: names('The same across the top.'),
      filters: names('The same above the table.'),
      values: {
        type: 'array',
        items: {
          type: 'object',
          properties: {
            field: { type: 'string' },
            function: { type: 'string', enum: FUNCTIONS },
            show_as: { type: 'string', enum: SHOW },
            base_field: { type: 'string', description: 'What show_as compares along.' },
            base_item: { type: 'string', description: 'An item of it, "previous" or "next".' },
            name: { type: 'string' },
            number_format: { type: 'string' },
          },
          required: ['field'],
        },
        description: 'What it works out, in place of what’s there.',
      },
      sort: { type: 'object', additionalProperties: true, description: '{ "field": "Region", "order": "ascending" | "descending" | "manual", "by": "Sum of Sales" }. Without by, by name.' },
      show_items: { type: 'object', additionalProperties: true, description: 'The items a field shows, like { "Region": ["North", "South"] }, or null for all.' },
      fold: { type: 'object', additionalProperties: true, description: 'Items to fold away, the others opened, like { "Region": ["North"] }.' },
      top: { type: 'object', additionalProperties: true, description: 'Shows only the items with the largest totals: { "field": "Product", "count": 10, "by": "Sum of Sales", "smallest": false }, or count null for all.' },
      group: { type: 'object', additionalProperties: true, description: 'Dates: { "field": "Date", "by": ["years", "months"] }. Numbers: { "field": "Age", "step": 10, "start": 0, "end": 100 }. Items: { "field": "Region", "items": ["North", "East"], "name": "Upper" }.' },
      ungroup: { type: 'string', description: 'A field.' },
      calculated_field: { type: 'object', additionalProperties: true, description: '{ "name": "Margin", "formula": "=Profit/Sales" }. An empty formula deletes it.' },
      form: { type: 'string', enum: ['compact', 'outline', 'tabular'] },
      subtotals: { type: 'string', enum: ['none', 'above', 'below'] },
      total_row: { type: 'boolean' },
      total_column: { type: 'boolean' },
      style: { type: 'string', description: 'Like PivotStyleMedium9, or "" for none.' },
      refresh: { type: 'boolean', description: 'Works it out again from its data. Without a name, all of them.' },
      delete: { type: 'boolean' },
      replace: { type: 'boolean', description: 'Lets it write over cells that aren’t empty.' },
    },
    required: ['document'],
  },
}

const all = (e: SheetsEngine) => e.sheets.flatMap((_, s) => e.pivotsOf(s).map(([name, range]) => ({ s, name, range })))

/** The PivotTables on a sheet, a line each. */
export function describePivots(e: SheetsEngine, s: number): string[] {
  return e.pivotsOf(s).map(([name]) => {
    const view = e.pivotNamed(s, name)
    return view ? describe(view) : name
  })
}

function describe(v: PivotView): string {
  const field = (f: number) => (f === VALUES ? ALL_VALUES : v.fields[f].name)
  const parts = [`${v.name}, ${v.range}, of ${v.source || 'data outside the workbook'}`]
  if (v.locked) return `${parts[0]}. ${v.locked}`
  for (const area of ['rows', 'columns', 'filters'] as const) if (v[area].length) parts.push(`${area} ${v[area].map(field).join(', ')}`)
  if (v.values.length) parts.push(`values ${v.values.map((x) => `“${x.name}” (${x.function} of ${v.fields[x.field].name}${x.show === 'normal' ? '' : `, as ${x.show}`})`).join(', ')}`)
  const filtered = v.fields.filter((f) => f.filtered).map((f) => f.name)
  if (filtered.length) parts.push(`filtered by ${filtered.join(', ')}`)
  return `${parts.join('; ')}. Fields: ${v.fields.map((f) => f.name).join(', ')}`
}

export function editPivot(e: SheetsEngine, args: Args): Answer {
  const over = bool(args, 'replace') === true
  const said = <T,>(out: T | PivotRefusal | null): T | null => {
    if (out && typeof out === 'object' && 'error' in out) throw new ToolError(out.over ? 'It needs cells that have something in them. Give replace to write over them, or put it elsewhere with to.' : out.error)
    return out as T | null
  }
  const place = (text: string): [number, number, number] => {
    const [sheet, row, col] = e.doc.findPlace(e.state.sheet, text)
    if (sheet === undefined) throw new ToolError(`“${text}” isn’t a cell like Report!A3.`)
    return [sheet, row, col]
  }
  const asked = str(args, 'name')?.trim()
  const source = str(args, 'source')
  const to = str(args, 'to')
  if (!asked && !source && bool(args, 'refresh')) {
    const { left } = said(e.refreshPivots(over)) ?? { left: [] }
    return { text: left.length ? `Refreshed all but these. ${left.map(([name, why]) => `${name}: ${why}`).join(' ')}` : 'Refreshed every PivotTable.' }
  }
  const there = asked ? all(e).find((p) => p.name.toLowerCase() === asked.toLowerCase()) : undefined
  if (!source && !there) {
    const known = all(e).map((p) => p.name)
    throw new ToolError(known.length ? `Give the name of a PivotTable: ${known.join(', ')}. Or give source to make one.` : 'This workbook has no PivotTables. Give source to make one.')
  }
  if (source && there) throw new ToolError(`There’s a PivotTable called ${there.name} already. Give new_source to change its data.`)

  let at = there ?? { s: -1, name: '' }
  const view = () => e.pivotNamed(at.s, at.name)!
  const change = (op: PivotOp) => void said(e.changePivot(at.s, at.name, op, over))
  const fieldOf = (name: unknown): number => {
    const v = view()
    const want = String(name ?? '').trim().toLowerCase()
    const found = v.fields.findIndex((f) => f.name.toLowerCase() === want)
    const i = found >= 0 ? found : v.fields.findIndex((f) => f.source?.toLowerCase() === want)
    if (i < 0) throw new ToolError(`It has no field “${String(name)}”. Fields: ${v.fields.map((f) => f.name).join(', ')}.`)
    return i
  }
  const valueOf = (name: unknown): number => {
    const v = view()
    const i = v.values.findIndex((x) => x.name.trim().toLowerCase() === String(name).trim().toLowerCase())
    if (i < 0) throw new ToolError(`It has no value “${String(name)}”. Values: ${v.values.map((x) => x.name).join(', ') || 'none'}.`)
    return i
  }
  const itemsOf = (field: number, wanted: unknown): number[] => {
    if (!Array.isArray(wanted)) throw new ToolError('Give the items as a list.')
    const items = e.pivotItems(at.s, at.name, field)
    return wanted.map((w) => {
      const item = items.find((i) => i.label.toLowerCase() === String(w).trim().toLowerCase())
      if (!item) throw new ToolError(`“${String(w)}” isn’t an item of ${view().fields[field].name}. It has ${items.slice(0, 40).map((i) => i.label).join(', ')}${items.length > 40 ? '…' : ''}.`)
      return item.item
    })
  }
  const object = (key: string): Record<string, unknown> | undefined => {
    const v = args[key]
    if (v === undefined) return undefined
    if (!v || typeof v !== 'object' || Array.isArray(v)) throw new ToolError(`${key} is an object.`)
    return v as Record<string, unknown>
  }

  const setArea = (area: Exclude<PivotArea, 'values'>, list: unknown[]) => {
    const wanted = list.map((n) => (String(n).toLowerCase() === ALL_VALUES.toLowerCase() && !view().fields.some((f) => f.name.toLowerCase() === 'values') ? VALUES : fieldOf(n)))
    for (const f of view()[area]) if (f !== VALUES && !wanted.includes(f)) change({ do: 'remove', field: f })
    let i = 0
    for (const field of wanted) {
      // The values are among the rows or columns only while there are several.
      if (field === VALUES && ![...view().rows, ...view().columns].includes(VALUES)) continue
      if (view()[area][i] !== field) change({ do: 'place', field, area, at: i })
      i++
    }
  }
  const setValues = (list: unknown[]) => {
    list.forEach((given, i) => {
      const v = (given && typeof given === 'object' ? given : { field: given }) as Args
      const field = fieldOf(v.field)
      const fun = str(v, 'function')
      if (fun !== undefined && !FUNCTIONS.includes(fun)) throw new ToolError(`function is ${FUNCTIONS.join(', ')}.`)
      const show = str(v, 'show_as')
      if (show !== undefined && !SHOW.includes(show)) throw new ToolError(`show_as is ${SHOW.join(', ')}.`)
      const had = view().values.findIndex((x, j) => j >= i && x.field === field && (!fun || x.function === fun))
      if (had < 0) change({ do: 'place', field, area: 'values', at: i, ...(fun ? { function: fun } : {}) })
      else if (had !== i) change({ do: 'moveValue', value: had, to: i })
      const patch: Record<string, unknown> = {}
      if (show !== undefined) patch.show = show
      if (v.base_field !== undefined) patch.baseField = fieldOf(v.base_field)
      if (v.base_item !== undefined) {
        const item = String(v.base_item)
        patch.baseItem = item === 'previous' || item === 'next' ? item : itemsOf((patch.baseField as number | undefined) ?? view().values[i].baseField, [item])[0]
      }
      if (str(v, 'name')) patch.name = str(v, 'name')
      if (str(v, 'number_format') !== undefined) patch.format = str(v, 'number_format')
      if (Object.keys(patch).length) change({ do: 'setValue', value: i, patch })
    })
    for (let i = view().values.length - 1; i >= list.length; i--) change({ do: 'removeValue', value: i })
  }
  const group = (g: Record<string, unknown>) => {
    const field = fieldOf(g.field)
    if (Array.isArray(g.items)) return change({ do: 'group', field, by: { of: 'items', items: itemsOf(field, g.items), name: g.name ? String(g.name) : null } })
    if (g.by !== undefined) {
      const units = (Array.isArray(g.by) ? g.by : [g.by]).map(String)
      if (units.some((u) => !UNITS.includes(u))) throw new ToolError(`by is a list of ${UNITS.join(', ')}.`)
      return change({ do: 'group', field, by: { of: 'dates', units, start: g.start ? String(g.start) : null, end: g.end ? String(g.end) : null, step: num(g, 'step') ?? null } })
    }
    return change({ do: 'group', field, by: { of: 'numbers', start: num(g, 'start') ?? null, end: num(g, 'end') ?? null, step: need(num(g, 'step'), 'the step') } })
  }

  let gone = false
  const before = e.editRevision
  const work = () => {
    if (source) {
      const made = said(e.createPivot(source, to ? place(to) : null, over))
      if (!made) throw new ToolError('Couldn’t make it.')
      at = { s: made.sheet, name: made.name }
      if (asked) {
        change({ do: 'setOptions', patch: { name: asked } })
        at.name = asked
      }
    } else if (bool(args, 'delete')) {
      change({ do: 'delete' })
      gone = true
      return
    }
    if (view().locked) throw new ToolError(view().locked!)
    if (!source && to) {
      const [sheet, row, col] = place(to)
      change({ do: 'move', sheet, row, col })
      at.s = sheet
    }
    const data = str(args, 'new_source')
    if (data) change({ do: 'setSource', source: data })
    if (bool(args, 'refresh')) change({ do: 'refresh' })
    const calculated = object('calculated_field')
    if (calculated) {
      const name = String(calculated.name ?? '')
      const field = view().fields.findIndex((f) => f.formula && f.name.toLowerCase() === name.toLowerCase())
      change({ do: 'calculate', field: field < 0 ? null : field, name, formula: String(calculated.formula ?? '') })
    }
    // Before the areas: the fields that grouping makes can go in them.
    const g = object('group')
    if (g) {
      if (!view().fields[fieldOf(g.field)].area) change({ do: 'place', field: fieldOf(g.field), area: 'rows', at: null })
      group(g)
    }
    const ungroup = str(args, 'ungroup')
    if (ungroup) change({ do: 'ungroup', field: fieldOf(ungroup), items: null })
    if (args.values !== undefined) {
      if (!Array.isArray(args.values)) throw new ToolError('values is a list, like [{ "field": "Sales", "function": "sum" }].')
      setValues(args.values)
    }
    for (const area of ['rows', 'columns', 'filters'] as const) {
      if (args[area] === undefined) continue
      if (!Array.isArray(args[area])) throw new ToolError(`${area} is a list of fields.`)
      setArea(area, args[area])
    }
    for (const [name, items] of Object.entries(object('show_items') ?? {})) {
      const field = fieldOf(name)
      const on = items === null ? null : itemsOf(field, items)
      change(on ? { do: 'pick', field, hidden: e.pivotItems(at.s, at.name, field).map((i) => i.item).filter((i) => !on.includes(i)) } : { do: 'clearFilters', field })
    }
    const top = object('top')
    if (top) {
      const field = fieldOf(top.field)
      change({ do: 'filter', field, filter: top.count === null ? null : { kind: 'count', first: String(num(top, 'count') ?? 10), value: top.by === undefined ? 0 : valueOf(top.by), bottom: top.smallest === true } })
    }
    const sort = object('sort')
    if (sort) {
      const order = String(sort.order ?? 'ascending')
      if (!['ascending', 'descending', 'manual'].includes(order)) throw new ToolError('order is ascending, descending or manual.')
      change({ do: 'sort', field: fieldOf(sort.field), down: order === 'manual' ? null : order === 'descending', by: sort.by === undefined || sort.by === null ? null : valueOf(sort.by) })
    }
    for (const [name, items] of Object.entries(object('fold') ?? {})) {
      const field = fieldOf(name)
      change({ do: 'fold', field, item: null, folded: false })
      for (const item of itemsOf(field, items)) change({ do: 'fold', field, item, folded: true })
    }
    const patch: Record<string, unknown> = {}
    const [form, subtotals, style] = [str(args, 'form'), str(args, 'subtotals'), str(args, 'style')]
    if (form !== undefined) {
      if (!['compact', 'outline', 'tabular'].includes(form)) throw new ToolError('form is compact, outline or tabular.')
      patch.form = form
    }
    if (subtotals !== undefined) {
      if (!['none', 'above', 'below'].includes(subtotals)) throw new ToolError('subtotals is none, above or below.')
      patch.subtotals = subtotals !== 'none'
      if (subtotals !== 'none') patch.onTop = subtotals === 'above'
    }
    if (style !== undefined) {
      if (style && !e.pivotStyles().some((s) => s.name === style)) throw new ToolError(`There’s no style “${style}”. They’re like PivotStyleLight16, PivotStyleMedium9 and PivotStyleDark2, 1 to 28 of each.`)
      patch.style = style
    }
    for (const [arg, key] of [['total_row', 'grandRows'], ['total_column', 'grandColumns']] as const) if (bool(args, arg) !== undefined) patch[key] = bool(args, arg)
    if (Object.keys(patch).length) change({ do: 'setOptions', patch })
  }
  try {
    grouped(e, work)
  } catch (err) {
    // None of it, so the agent can put it right and ask again.
    if (e.editRevision !== before) e.run({ cmd: 'undo' })
    throw err
  }
  if (gone) return { text: `Deleted ${at.name}. Its data is still there.` }
  const [r0, c0] = place(view().range.split(':')[0].includes('!') ? view().range.split(':')[0] : `'${e.sheets[at.s].name.replaceAll("'", "''")}'!${view().range.split(':')[0]}`).slice(1)
  e.run({ cmd: 'select', sheet: at.s, anchor: [r0, c0], focus: [r0, c0] })
  return { text: `${source ? 'Made' : 'Changed'} it on ${e.sheets[at.s].name}: ${describe(view())}.` }
}
