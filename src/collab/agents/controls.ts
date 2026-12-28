// An agent's form controls (content controls) in a Word document: filling them in, and making and changing them.

import { CONTROLS } from '../../editors/docx/controlKinds'
import { dayFormats, formatDay } from '../../engine/word/dates'
import type { ControlInfo, WordEngine } from '../../engine/word/engine'
import { type Answer, type Args, bool, clip, doc, grouped, int, paraRef, str, type Tool, ToolError } from './common'
import type { Paragraphs } from './references'

const KINDS: Record<string, keyof typeof CONTROLS> = { text: 'text', check_box: 'checkBox', drop_down: 'dropDown', combo_box: 'comboBox', date: 'date' }
const NAMES = Object.fromEntries(Object.entries(KINDS).map(([name, kind]) => [kind, name]))

export const CONTROL_TOOL: Tool = {
  name: 'edit_form_control',
  description:
    'Word: fills in form control `number`, changes or removes it, or adds one to a paragraph. With only `document`, lists the ones there are. Fill a form in with this, not by replacing its paragraphs.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      number: { type: 'integer', description: 'One that’s there, by its number in the list.' },
      value: { type: 'string', description: 'Text, one of its choices, a day like "2026-12-28", or "checked" or "unchecked". "" empties it.' },
      add: { type: 'string', enum: Object.keys(KINDS), description: 'Adds one to `paragraph`.' },
      paragraph: paraRef('For a new one'),
      after_text: { type: 'string', description: 'The words a new one goes right after. Default: the end of the paragraph.' },
      title: { type: 'string' },
      placeholder: { type: 'string', description: 'What it asks for while it’s empty.' },
      choices: { type: 'array', items: { type: 'string' }, description: 'All of them, for a drop_down or combo_box.' },
      date_format: { type: 'string', description: 'Like "d MMMM yyyy".' },
      cant_be_deleted: { type: 'boolean' },
      cant_be_edited: { type: 'boolean', description: 'What’s in it.' },
      remove: { type: 'boolean', description: 'Takes it away and leaves its text.' },
    },
    required: ['document'],
  },
}

const controls = (e: WordEngine) => JSON.parse(e.doc.controls(true) ?? '[]') as ControlInfo[]

function said(c: ControlInfo, n: number, paragraph: number) {
  const value = c.kind === 'checkBox' ? (c.checked ? 'checked' : 'unchecked') : c.kind === 'picture' ? '' : c.empty ? `empty, asks “${clip(c.placeholder)}”` : `“${clip(c.text)}”`
  const more = [
    c.choices.length && `choices: ${c.choices.map((t) => `“${clip(t)}”`).join(', ')}`,
    c.noEdit && 'can’t be edited',
    c.noDelete && 'can’t be deleted',
  ].filter(Boolean)
  return `${n}. ${NAMES[c.kind] ?? (c.kind === 'picture' ? 'picture' : 'other')}${c.title ? ` “${clip(c.title)}”` : ''} in paragraph ${paragraph}${value && `: ${value}`}${more.length ? ` (${more.join('; ')})` : ''}`
}

export function controlTool(e: WordEngine, args: Args, paras: Paragraphs): Answer {
  const now = paras.now()
  const lines = (list: ControlInfo[], only?: string) => {
    const all = paras.now()
    return list.flatMap((c, i) => (only && c.key !== only ? [] : [said(c, i + 1, all.findIndex((p) => p.path.join() === c.path.join()) + 1)])).join('\n')
  }
  const run = (draft: { do: string; [key: string]: unknown }, failed: string) => {
    if (!e.run<boolean>({ cmd: 'control', draft })) throw new ToolError(failed)
  }
  const add = str(args, 'add')
  const number = int(args, 'number')
  const there = controls(e)
  if (!add && number === undefined) return { text: there.length ? lines(there) : 'There are no form controls in the document.' }

  const value = str(args, 'value')
  const format = str(args, 'date_format')
  const choices = Array.isArray(args.choices) ? (args.choices as unknown[]).map(String) : undefined
  const title = str(args, 'title')
  const placeholder = str(args, 'placeholder')
  const [noDelete, noEdit] = [bool(args, 'cant_be_deleted'), bool(args, 'cant_be_edited')]
  let key = ''
  grouped(e, () => {
    if (add) {
      const kind = KINDS[add]
      if (!kind) throw new ToolError(`add is one of ${Object.keys(KINDS).join(', ')}.`)
      const n = paras.at('paragraph')
      const p = n === undefined ? undefined : now[n - 1]
      if (!p) throw new ToolError(`Give the paragraph a new one goes in, from 1 to ${now.length}.`)
      const after = str(args, 'after_text')
      const at = after ? p.text.indexOf(after) : p.text.length
      if (at < 0) throw new ToolError(`Paragraph ${n} doesn’t say “${clip(after!)}”.`)
      const to = at + (after?.length ?? 0)
      e.run({ cmd: 'select', anchor: [p.path, to], focus: [p.path, to] })
      run({ do: 'insert', kind, text: navigator.language, set: { format: format ?? dayFormats(navigator.language)[0] } }, 'It can’t go there.')
      key = e.state.control?.key ?? ''
    } else {
      const c = there[number! - 1]
      if (!c) throw new ToolError(`There’s no form control ${number}; the document has ${there.length}.`)
      key = c.key
      if (bool(args, 'remove')) return run({ do: 'remove', key }, 'That one can’t be removed.')
    }
    const set = { title, placeholder, choices, format: add ? undefined : format, noDelete }
    const changes = Object.values(set).some((v) => v !== undefined)
    if (changes) e.run({ cmd: 'control', draft: { do: 'change', key, set } })
    const c = controls(e).find((c) => c.key === key)
    if (!c) throw new ToolError('It isn’t there any more. List them again.')
    const lang = c.lang || navigator.language
    const day = c.kind === 'date' ? (value ?? (format && c.date)) : undefined
    if (c.noEdit && (value !== undefined || day)) throw new ToolError(`What’s in ${add ? 'it' : `form control ${number}`} can’t be edited: whoever made the document locked it.`)
    if (day) {
      if (!/^\d{4}-\d\d-\d\d$/.test(day) || Number.isNaN(Date.parse(day))) throw new ToolError('Give the day like "2026-12-28".')
      run({ do: 'date', key, date: day, text: formatDay(day, c.format || dayFormats(lang)[0], lang) }, 'That day can’t go in it.')
    } else if (value === '') run({ do: 'clear', key }, 'That one can’t be emptied.')
    else if (value !== undefined && c.kind === 'checkBox') {
      if (!/^(un)?checked$/i.test(value)) throw new ToolError('Give "checked" or "unchecked".')
      run({ do: 'check', key, on: /^checked$/i.test(value) }, 'That box can’t be checked.')
    } else if (value !== undefined && c.kind === 'dropDown') run({ do: 'choose', key, text: value }, `It isn’t one of its choices: ${c.choices.join(', ')}.`)
    else if (value !== undefined) run({ do: 'text', key, text: value }, 'That can’t go in it.')
    if (noEdit !== undefined) e.run({ cmd: 'control', draft: { do: 'change', key, set: { noEdit } } })
  })
  return { text: bool(args, 'remove') ? 'Took it away, and left its text.' : 'Done.', after: () => `\n${bool(args, 'remove') ? lines(controls(e)) : lines(controls(e), key)}` }
}
