// Sparklines, the small charts in cells, for an agent: listing them, and one tool that adds, changes and deletes them.

import type { SheetsEngine } from '../../engine/sheets/engine'
import type { SparkKind, SparkMark, SparkOp, SparkPatch, SparkView } from '../../engine/sheets/sparks'
import { type Answer, type Args, bool, doc, hexColor, num, str, type Tool, ToolError } from './common'

const KINDS: SparkKind[] = ['line', 'column', 'winLoss']
const MARKS: SparkMark[] = ['high', 'low', 'first', 'last', 'negative', 'markers']
const limit = { type: ['number', 'string'], description: 'A number, "own" for each one’s own, or "group" for the same in all of them.' }

export const SPARK_TOOL: Tool = {
  name: 'edit_sparklines',
  description: 'Excel: adds sparklines, small charts in cells, one for each row or column of `data`, or changes or deletes the ones in `range`. A change is for their whole group. Give only what changes.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      sheet: { type: 'string', description: 'Default: the first sheet.' },
      range: { type: 'string', description: 'The cells they’re in, or go in: one row or column, like G2:G6.' },
      data: { type: 'string', description: 'Adds new ones, of these cells, like B2:F6.' },
      kind: { type: 'string', enum: KINDS },
      color: { type: 'string', description: 'The line’s or columns’, like #4472C4.' },
      marks: { type: 'object', description: 'Points to mark, each a color, true or false.', properties: Object.fromEntries(MARKS.map((m) => [m, { type: ['string', 'boolean'] }])) },
      weight: { type: 'number', description: 'A line’s, in points.' },
      axis: { type: 'boolean', description: 'Shows a line at 0.' },
      min: limit,
      max: limit,
      empty_cells: { type: 'string', enum: ['gap', 'zero', 'span'] },
      delete: { type: 'boolean' },
    },
    required: ['document', 'range'],
  },
}

/** A sheet's groups of sparklines, a line each. */
export const describeSparks = (e: SheetsEngine, s: number): string[] => e.sparksOf(s).map(describe)

function describe(v: SparkView): string {
  const color = (name: string) => v.colors.find(([n]) => n === name)?.[1]
  const parts = [`${v.kind === 'winLoss' ? 'win/loss' : v.kind} in ${v.to ?? `${v.count} cells`}${v.data ? ` of ${v.data}` : ''}`, `color #${color('series')}`]
  if (v.marks.length) parts.push(`marks ${v.marks.map((m) => `${m} #${color(m)}`).join(', ')}`)
  if (v.axis) parts.push('axis')
  if (v.min !== 'own' || v.max !== 'own') parts.push(`from ${v.min} to ${v.max}`)
  return parts.join(', ')
}

export function editSparks(e: SheetsEngine, args: Args, sheet: number, range: { r0: number; c0: number; r1: number; c1: number }): Answer {
  const run = (op: SparkOp) => {
    const out = e.changeSparks(op, sheet)
    if (out && 'error' in out) throw new ToolError(out.error)
  }
  if (bool(args, 'delete')) {
    run({ spark: 'clear', range })
    return { text: 'Deleted the sparklines there.' }
  }
  const patch: SparkPatch = {}
  const kind = str(args, 'kind') as SparkKind | undefined
  if (kind !== undefined && !KINDS.includes(kind)) throw new ToolError('kind is line, column or winLoss.')
  if (kind) patch.kind = kind
  const colors: Record<string, string> = {}
  const color = str(args, 'color')
  if (color !== undefined) colors.series = hexColor(color, 'color')
  const marks = args.marks
  if (marks !== undefined) {
    if (typeof marks !== 'object' || marks === null) throw new ToolError('marks is an object like {"high": "#C00000", "last": true}.')
    patch.marks = {}
    for (const [name, to] of Object.entries(marks)) {
      if (!MARKS.includes(name as SparkMark)) throw new ToolError(`marks has ${MARKS.slice(0, -1).join(', ')} and markers, for all points.`)
      patch.marks[name as SparkMark] = to !== false && to !== 'false'
      if (typeof to === 'string' && !['true', 'false'].includes(to)) colors[name] = hexColor(to, `${name}’s color`)
    }
  }
  if (Object.keys(colors).length) patch.colors = colors
  const weight = num(args, 'weight')
  if (weight !== undefined) patch.weight = weight
  const axis = bool(args, 'axis')
  if (axis !== undefined) patch.axis = axis
  for (const key of ['min', 'max'] as const) {
    const to = num(args, key) ?? str(args, key)
    if (to === undefined) continue
    if (typeof to === 'string' && to !== 'own' && to !== 'group') throw new ToolError(`${key} is a number, own or group.`)
    patch[key] = to as 'own'
  }
  const blanks = str(args, 'empty_cells')
  if (blanks !== undefined && !['gap', 'zero', 'span'].includes(blanks)) throw new ToolError('empty_cells is gap, zero or span.')
  if (blanks) patch.blanks = blanks as 'gap'
  const data = str(args, 'data')
  const to = str(args, 'range')!
  if (data !== undefined) run({ spark: 'add', data, to: to.replace(/^.*!/, ''), kind: kind ?? 'line' })
  else if (!Object.keys(patch).length) throw new ToolError('Give data to add sparklines, what to change, or delete.')
  if (Object.keys(patch).length) run({ spark: 'set', range, patch })
  const now = e.sparksOf(sheet)
  if (!now.length) throw new ToolError('There are no sparklines on that sheet. Give data to add some.')
  return { text: `Sparklines on ${e.sheets[sheet].name}: ${describeSparks(e, sheet).join('; ')}.` }
}
