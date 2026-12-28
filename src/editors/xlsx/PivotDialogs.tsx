// The PivotTable dialogs: making and moving one, a field's and a value's settings, groups, and
// calculated fields and items.

import { Trash2 } from 'lucide-react'
import type { ReactNode } from 'react'
import { useState } from 'react'
import { Button, Checkbox, IconButton, Modal, Segmented, SelectField, TextArea, TextField } from '../../components/ui'
import type { SheetsEngine } from '../../engine/sheets/engine'
import type { PivotFunction, PivotOp, PivotView } from '../../engine/sheets/pivot'
import { NUMBER_FORMATS } from './numberFormats'
import type { PivotDialog } from './PivotPanel'
import { FUNCTIONS, SHOW_AS, UNITS } from './pivotWords'

export interface PivotDialogProps {
  engine: SheetsEngine
  dialog: PivotDialog
  view: PivotView | null
  /** The cells a new one is made from, and where one goes. */
  source: string
  place: string
  onChange: (...ops: PivotOp[]) => void
  onCreate: (source: string, place: string | null) => void
  onMove: (place: string) => void
  onClose: () => void
}

export default function PivotDialogs(props: PivotDialogProps) {
  const { dialog, view } = props
  if (dialog.kind === 'create') return <Create {...props} />
  if (!view) return null
  if (dialog.kind === 'move') return <Create {...props} moving />
  if (dialog.kind === 'field') return <Field {...props} view={view} field={dialog.field} />
  if (dialog.kind === 'value') return <Value {...props} view={view} value={dialog.value} />
  if (dialog.kind === 'group') return <Group {...props} view={view} field={dialog.field} />
  return <Calculated {...props} view={view} item={dialog.kind === 'item' ? dialog : null} />
}

/** `stays` leaves it open for `onOk` to close. */
export function Box({ title, ok, ready = true, stays, onOk, onClose, more, children }: { title: string; ok: string; ready?: boolean; stays?: boolean; onOk: () => void; onClose: () => void; more?: ReactNode; children: ReactNode }) {
  const go = () => {
    if (!ready) return
    if (!stays) onClose()
    onOk()
  }
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div
        className="sort-dialog pivot-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.target as Element).matches('input:not([type="checkbox"])')) go()
          if (e.key !== 'Escape' && e.key !== 'Tab') e.stopPropagation()
        }}
      >
        <h2>{title}</h2>
        {children}
        <div className="filter-buttons">
          {more}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!ready} onClick={go}>
            {ok}
          </Button>
        </div>
      </div>
    </Modal>
  )
}

function Create({ source, place, moving, onCreate, onMove, onClose }: PivotDialogProps & { moving?: boolean }) {
  const [from, setFrom] = useState(source)
  const [where, setWhere] = useState<'new' | 'here'>(moving ? 'here' : 'new')
  const [at, setAt] = useState(moving ? place : '')
  return (
    <Box
      title={moving ? 'Move PivotTable' : 'Make a PivotTable'}
      ok={moving ? 'Move' : 'Make'}
      ready={(moving || !!from.trim()) && (where === 'new' || !!at.trim())}
      onOk={() => (moving ? onMove(at) : onCreate(from, where === 'new' ? null : at))}
      onClose={onClose}
    >
      {!moving && (
        <>
          <TextField autoFocus label="Data" value={from} onChange={(e) => setFrom(e.currentTarget.value)} />
          <Segmented value={where} options={[{ value: 'new', label: 'On a new sheet' }, { value: 'here', label: 'At a cell' }]} onChange={setWhere} />
        </>
      )}
      {where === 'here' && <TextField autoFocus={moving} label="Cell" placeholder="Sheet1!G3" value={at} onChange={(e) => setAt(e.currentTarget.value)} />}
    </Box>
  )
}

function Field({ view, field, onChange, onClose }: PivotDialogProps & { view: PivotView; field: number }) {
  const f = view.fields[field]
  const [name, setName] = useState(f.name)
  const [subtotals, setSubtotals] = useState<'auto' | 'none' | 'own'>(!f.subtotals ? 'none' : f.functions.length ? 'own' : 'auto')
  const [functions, setFunctions] = useState<PivotFunction[]>(f.functions.length ? f.functions : ['sum'])
  const [form, setForm] = useState(f.form)
  const [flags, setFlags] = useState({ onTop: f.onTop, repeat: f.repeat, blankRows: f.blankRows, showEmpty: f.showEmpty })
  const patch = { name: name === f.name ? undefined : name, subtotals: subtotals === 'own' ? functions : subtotals === 'auto', form, ...flags }
  const check = (key: keyof typeof flags, label: string) => <Checkbox label={label} checked={flags[key]} onChange={(on) => setFlags({ ...flags, [key]: on })} />
  return (
    <Box title={`${f.name} settings`} ok="Done" ready={subtotals !== 'own' || functions.length > 0} onOk={() => onChange({ do: 'setField', field, patch })} onClose={onClose}>
      <TextField autoFocus label="Name" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <div className="subtotal-how">
        <SelectField label="Subtotals" value={subtotals} options={[{ value: 'auto', label: 'Automatic' }, { value: 'none', label: 'None' }, { value: 'own', label: 'Pick functions' }]} onChange={(v) => setSubtotals(v as typeof subtotals)} />
        <SelectField label="Form" value={form} options={[{ value: 'compact', label: 'Compact' }, { value: 'outline', label: 'Outline' }, { value: 'tabular', label: 'Tabular' }]} onChange={(v) => setForm(v as typeof form)} />
      </div>
      {subtotals === 'own' && (
        <div className="grid-2">
          {FUNCTIONS.map((x) => (
            <Checkbox key={x.value} label={x.label} checked={functions.includes(x.value)} onChange={(on) => setFunctions(on ? [...functions, x.value] : functions.filter((o) => o !== x.value))} />
          ))}
        </div>
      )}
      {check('onTop', 'Put its subtotal above its rows')}
      {check('repeat', 'Repeat its labels on every row')}
      {check('blankRows', 'Leave a blank row after each item')}
      {check('showEmpty', 'Show items without data')}
    </Box>
  )
}

function Value({ engine, view, value, onChange, onClose }: PivotDialogProps & { view: PivotView; value: number }) {
  const v = view.values[value]
  const [name, setName] = useState(v.name)
  const [fn, setFn] = useState<PivotFunction>(v.function)
  const [show, setShow] = useState(v.show)
  const how = SHOW_AS.find((s) => s.value === show)
  const placed = [...view.rows, ...view.columns].filter((f) => f >= 0)
  const [baseField, setBaseField] = useState(placed.includes(v.baseField) ? v.baseField : placed.at(-1))
  const [baseItem, setBaseItem] = useState(String(SHOW_AS.find((s) => s.value === v.show)?.item ? v.baseItem : 'previous'))
  const [format, setFormat] = useState(v.format)
  const items = how?.item && baseField !== undefined ? engine.pivotItems(view.sheet, view.name, baseField) : []
  const formats = NUMBER_FORMATS.some((f) => f.value === format) ? NUMBER_FORMATS : [...NUMBER_FORMATS, { value: format, label: format }]
  const calculated = !!view.fields[v.field]?.formula
  const patch = {
    name: name === v.name ? undefined : name,
    function: fn === v.function ? undefined : fn,
    show,
    ...(how?.base ? { baseField } : {}),
    ...(how?.item ? { baseItem: /^\d+$/.test(baseItem) ? Number(baseItem) : baseItem } : {}),
    format: format === v.format ? undefined : format,
  }
  return (
    <Box title={`${v.name} settings`} ok="Done" ready={!how?.base || baseField !== undefined} onOk={() => onChange({ do: 'setValue', value, patch })} onClose={onClose}>
      <TextField autoFocus label="Name" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <SelectField label="Summarize by" value={fn} options={FUNCTIONS} disabled={calculated} onChange={(f) => setFn(f as PivotFunction)} />
      <SelectField label="Show" value={show} options={SHOW_AS} onChange={setShow} />
      {how?.base && (
        <div className="subtotal-how">
          <SelectField label="Along" value={baseField === undefined ? null : String(baseField)} placeholder="Add a row or column" options={placed.map((f) => ({ value: String(f), label: view.fields[f].name }))} onChange={(f) => (setBaseField(Number(f)), setBaseItem('previous'))} />
          {how.item && (
            <SelectField label="Item" value={baseItem} options={[{ value: 'previous', label: 'The one before' }, { value: 'next', label: 'The one after' }, ...items.map((i) => ({ value: String(i.item), label: i.label }))]} onChange={setBaseItem} />
          )}
        </div>
      )}
      <SelectField label="Format" value={format} options={formats} onChange={setFormat} />
    </Box>
  )
}

function Group({ view, field, onChange, onClose }: PivotDialogProps & { view: PivotView; field: number }) {
  const f = view.fields[field]
  const now = f.groups && f.groups.of !== 'items' ? f.groups : null
  const dates = now ? now.of === 'dates' : f.dates
  const [units, setUnits] = useState(now?.units.length ? now.units : ['months', 'years'])
  const [start, setStart] = useState(now && !now.auto[0] ? now.start : '')
  const [end, setEnd] = useState(now && !now.auto[1] ? now.end : '')
  const [step, setStep] = useState(String(now?.step ?? (dates ? 1 : 10)))
  const days = units.length === 1 && units[0] === 'days'
  const number = (t: string) => (t.trim() ? Number(t) : null)
  const by = dates ? { of: 'dates', units, start: start || null, end: end || null, step: days ? Number(step) : null } : { of: 'numbers', start: number(start), end: number(end), step: Number(step) }
  const ready = dates ? units.length > 0 : Number(step) > 0 && !Number.isNaN(number(start)) && !Number.isNaN(number(end))
  return (
    <Box title={`Group ${f.source ?? f.name}`} ok="Group" ready={ready} onOk={() => onChange({ do: 'group', field, by })} onClose={onClose}>
      {dates && (
        <div className="grid-2">
          {UNITS.map((u) => (
            <Checkbox key={u.value} label={u.label} checked={units.includes(u.value)} onChange={(on) => setUnits(on ? [...units, u.value] : units.filter((o) => o !== u.value))} />
          ))}
        </div>
      )}
      <div className="subtotal-how">
        <TextField label="From" placeholder={now?.auto[0] ? now.start : dates ? 'First date' : 'Smallest'} value={start} onChange={(e) => setStart(e.currentTarget.value)} />
        <TextField label="To" placeholder={now?.auto[1] ? now.end : dates ? 'Last date' : 'Largest'} value={end} onChange={(e) => setEnd(e.currentTarget.value)} />
      </div>
      {(days || !dates) && <TextField label={dates ? 'Days in each' : 'By'} inputMode="decimal" value={step} onChange={(e) => setStep(e.currentTarget.value)} />}
    </Box>
  )
}

function Calculated({ engine, view, item, onChange, onClose }: PivotDialogProps & { view: PivotView; item: { field: number; item?: number } | null }) {
  const items = item ? engine.pivotItems(view.sheet, view.name, item.field) : []
  const made = item ? items.filter((i) => i.formula).map((i) => ({ id: i.item, name: i.label, formula: i.formula! })) : view.fields.flatMap((f, id) => (f.formula ? [{ id, name: f.name, formula: f.formula }] : []))
  const [id, setId] = useState<number | null>(item?.item ?? null)
  const start = made.find((m) => m.id === id)
  const [name, setName] = useState(start?.name ?? '')
  const [formula, setFormula] = useState(start?.formula ?? '')
  const names = item ? items.filter((i) => i.item !== id).map((i) => i.label) : view.fields.filter((_, i) => i !== id).map((f) => f.source ?? f.name)
  const pick = (value: string) => {
    const one = made.find((m) => String(m.id) === value)
    setId(one?.id ?? null)
    setName(one?.name ?? '')
    setFormula(one?.formula ?? '')
  }
  const op = (formula: string) => (item ? { do: 'calculateItem', field: item.field, item: id, name, formula } : { do: 'calculate', field: id, name, formula })
  const quoted = (n: string) => (/^[\p{L}_][\p{L}\p{N}_.]*$/u.test(n) ? n : `'${n.replace(/'/g, "''")}'`)
  return (
    <Box
      title={item ? `Calculated items of ${view.fields[item.field].name}` : 'Calculated fields'}
      ok={id === null ? 'Add' : 'Change'}
      ready={!!name.trim() && !!formula.trim()}
      onOk={() => onChange(op(formula))}
      onClose={onClose}
      more={
        id !== null && (
          <IconButton label={`Delete ${start?.name ?? ''}`} onClick={() => (onClose(), onChange(op('')))}>
            <Trash2 size={14} />
          </IconButton>
        )
      }
    >
      {made.length > 0 && <SelectField label="Change" value={id === null ? '' : String(id)} options={[{ value: '', label: 'A new one' }, ...made.map((m) => ({ value: String(m.id), label: m.name }))]} onChange={pick} />}
      <TextField autoFocus label="Name" value={name} onChange={(e) => setName(e.currentTarget.value)} />
      <TextArea aria-label="Formula" placeholder={item ? 'Pens + Ink * 2' : 'Sales / Units'} value={formula} onChange={(e) => setFormula(e.currentTarget.value)} />
      <SelectField label={item ? 'Put in an item' : 'Put in a field'} value={null} placeholder="Pick one" options={names.map((n) => ({ value: n, label: n }))} onChange={(n) => setFormula((f) => `${f}${f && !/[\s(,]$/.test(f) ? ' ' : ''}${quoted(n)}`)} />
    </Box>
  )
}
