// Sorting and filtering: the inspector's block, the menu a filter's header button opens, and the
// dialog for sorting by several columns.

import { ArrowDownAZ, ArrowDownZA, ArrowUpDown, Funnel, FunnelX, Plus, RotateCw, Search, Sigma, Trash2 } from 'lucide-react'
import { memo, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Act, ActGrid } from '../blocks'
import { Button, Checkbox, IconButton, Modal, Section, SelectField, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { FilterColumn, FilterCondition, SheetsEngine, SortPlan, SubtotalPlan, Subtotals } from '../../engine/sheets/engine'
import { columnName } from '../../engine/sheets/engine'

export interface SortKey {
  col: number
  desc: boolean
}

/** What the sort and filter controls do; each says why itself when the engine refuses. */
export interface SortFilterActions {
  /** Sorts the selection, or the filter whose header row is `row`. */
  sort: (keys: SortKey[], how?: { header?: boolean; row?: number }) => void
  openSort: () => void
  openSubtotals: () => void
  toggleFilter: () => void
  clearFilter: (row: number, col: number) => void
  reapplyFilter: (row: number, col: number) => void
  setFilter: (row: number, col: number, off: string[], condition: FilterCondition | null) => void
}

export const SortFilterSection = memo(function SortFilterSection({ engine, actions }: { engine: SheetsEngine; actions: SortFilterActions }) {
  const { on, active, at, csv } = useEngineSelector(
    engine,
    (e) => {
      const [r, c] = e.state.anchor
      const filters = e.geometryOf(e.state.sheet).info.filters
      const f = filters?.find((f) => r >= f.row && r <= f.r1 && c >= f.c0 && c <= f.c1) ?? filters?.[0]
      return { on: !!f, active: !!f?.active.length, at: f ? `${f.row},${f.c0}` : '', csv: e.state.csv }
    },
    { on: false, active: false, at: '', csv: false },
  )
  const [row, col] = at.split(',').map(Number)
  const quick = (desc: boolean) => actions.sort([{ col: engine.state.anchor[1], desc }])
  return (
    <Section title="Sort and filter">
      <ActGrid fit>
        <Act icon={<ArrowDownAZ size={15} />} label="Sort A to Z" title="Sort the rows by the selected column, smallest or first letter first" onClick={() => quick(false)} />
        <Act icon={<ArrowDownZA size={15} />} label="Sort Z to A" title="Sort the rows by the selected column, largest or last letter first" onClick={() => quick(true)} />
        <Act icon={<ArrowUpDown size={15} />} label="Sort by…" title="Sort by more than one column" onClick={actions.openSort} />
        <Act
          icon={<Funnel size={15} />}
          label="Filter"
          active={on}
          disabled={csv}
          title={csv ? 'CSV files hold only cells. Save as an Excel workbook to filter.' : on ? 'Take the filter buttons away and show every row' : 'Put filter buttons on the first row of these cells'}
          onClick={actions.toggleFilter}
        />
        <Act icon={<Sigma size={15} />} label="Subtotals…" disabled={csv} title={csv ? 'CSV files hold only cells. Save as an Excel workbook to add subtotals.' : 'Add up a list by the values in one of its columns'} onClick={actions.openSubtotals} />
        {active && <Act icon={<FunnelX size={15} />} label="Show all" title="Clear every column’s filter" onClick={() => actions.clearFilter(row, col)} />}
        {active && <Act icon={<RotateCw size={15} />} label="Reapply" title="Filter again after changing cells" onClick={() => actions.reapplyFilter(row, col)} />}
      </ActGrid>
    </Section>
  )
})

const CONDITIONS: FilterChoice[] = [
  { value: '', label: 'Any value' },
  { value: 'equals', label: 'Is', blank: true },
  { value: 'notEqual', label: 'Is not', blank: true },
  { value: 'contains', label: 'Contains' },
  { value: 'notContains', label: 'Doesn’t contain' },
  { value: 'beginsWith', label: 'Begins with' },
  { value: 'endsWith', label: 'Ends with' },
  { value: 'greaterThan', label: 'Greater than, or after' },
  { value: 'greaterThanOrEqual', label: 'At least, or from' },
  { value: 'lessThan', label: 'Less than, or before' },
  { value: 'lessThanOrEqual', label: 'At most, or until' },
  { value: 'between', label: 'Between', values: 2 },
]
/** The values listed at once. The rest are found by searching. */
const LISTED = 500

/** The menu under a filter's header button: sort by the column, or pick what it shows. */
export function FilterMenu({ engine, row, col, anchor, actions, onClose }: { engine: SheetsEngine; row: number; col: number; anchor: { x: number; y: number }; actions: SortFilterActions; onClose: () => void }) {
  const [info] = useState<FilterColumn | null>(() => engine.filterColumn(engine.state.sheet, row, col))
  useEffect(() => {
    if (!info) onClose()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [info])
  if (!info) return null
  return (
    <FilterBox
      title={info.header.trim() || `column ${columnName(col)}`}
      anchor={anchor}
      items={info.items}
      numeric={info.numeric}
      active={info.active}
      clear="Clear this column’s filter"
      note={info.other ? 'This column has a kind of filter Writan can’t change, such as one by color. What you pick here replaces it.' : undefined}
      conditions={CONDITIONS}
      condition={info.condition}
      onSort={(desc) => actions.sort([{ col, desc }], { row })}
      onClear={() => actions.setFilter(row, col, [], null)}
      onPick={(off) => actions.setFilter(row, col, off, null)}
      onCondition={(condition) => actions.setFilter(row, col, [], condition)}
      onClose={onClose}
    />
  )
}

/** A condition to filter by. `values` is how many it needs typed, 1 unless it says; `blank` ones can be empty. */
export interface FilterChoice {
  value: string
  label: string
  values?: 0 | 1 | 2
  blank?: boolean
  /** It goes by what the items come to in one of `measures`. */
  measured?: boolean
}

/** What a filter's menu has, whatever it filters. */
export function FilterBox({ title, anchor, head, items, numeric, active, clear, note, conditions, condition: now, measures, onSort, onClear, onPick, onCondition, onClose }: {
  title: string
  anchor: { x: number; y: number }
  /** What goes over the rest. */
  head?: ReactNode
  items: { label: string; on: boolean }[]
  numeric: boolean
  active: boolean
  clear: string
  note?: string
  conditions: FilterChoice[]
  condition: (FilterCondition & { measure?: number }) | null
  measures?: { value: string; label: string }[]
  onSort: (desc: boolean) => void
  onClear: () => void
  /** Leaves these out. */
  onPick: (off: string[]) => void
  onCondition: (condition: FilterCondition & { measure: number }) => void
  onClose: () => void
}) {
  const [condition, setCondition] = useState({ op: '', value: '', value2: '', ...now, measure: now?.measure ?? 0 })
  const [query, setQuery] = useState('')
  const [picked, setPicked] = useState(() => new Set(items.filter((i) => i.on).map((i) => i.label)))
  const box = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState(anchor)
  useLayoutEffect(() => {
    const r = box.current!.getBoundingClientRect()
    setPos({ x: Math.max(8, Math.min(anchor.x, window.innerWidth - r.width - 8)), y: Math.max(8, Math.min(anchor.y, window.innerHeight - r.height - 8)) })
  }, [anchor, condition.op])

  const q = query.trim().toLowerCase()
  const name = (label: string) => label || '(Blanks)'
  const found = q ? items.filter((i) => name(i.label).toLowerCase().includes(q)) : items
  const search = (text: string) => {
    setQuery(text)
    // As in Excel: searching picks what it finds, and clearing it picks everything again.
    const t = text.trim().toLowerCase()
    setPicked(new Set(items.filter((i) => !t || name(i.label).toLowerCase().includes(t)).map((i) => i.label)))
  }
  const toggle = (labels: string[], on: boolean) =>
    setPicked((p) => {
      const next = new Set(p)
      for (const l of labels) {
        if (on) next.add(l)
        else next.delete(l)
      }
      return next
    })
  const any = found.some((i) => picked.has(i.label))
  const choice = conditions.find((c) => c.value === condition.op)
  const values = choice?.values ?? 1
  const ready = condition.op ? choice?.blank || ((!values || !!condition.value.trim()) && (values < 2 || !!condition.value2.trim())) : any
  const apply = () => {
    if (!ready) return
    onClose()
    if (condition.op) onCondition(condition)
    else onPick(items.filter((i) => !picked.has(i.label)).map((i) => i.label))
  }
  const act = (f: () => void) => () => {
    onClose()
    f()
  }
  return createPortal(
    <>
      <div className="menu-backdrop" onMouseDown={onClose} onContextMenu={(e) => (e.preventDefault(), onClose())} />
      <div
        ref={box}
        className="menu filter-menu"
        role="dialog"
        aria-label={`Filter ${title}`}
        style={{ left: pos.x, top: pos.y }}
        onKeyDown={(e) => {
          e.stopPropagation()
          if (e.key === 'Escape') onClose()
          else if (e.key === 'Enter' && (e.target as Element).matches('input:not([type="checkbox"])')) apply()
        }}
      >
        {head && <div className="filter-head">{head}</div>}
        <button type="button" className="menu-item" onClick={act(() => onSort(false))}>
          <ArrowDownAZ size={14} />
          <span className="label">{numeric ? 'Sort smallest to largest' : 'Sort A to Z'}</span>
        </button>
        <button type="button" className="menu-item" onClick={act(() => onSort(true))}>
          <ArrowDownZA size={14} />
          <span className="label">{numeric ? 'Sort largest to smallest' : 'Sort Z to A'}</span>
        </button>
        <button type="button" className="menu-item" disabled={!active} onClick={act(onClear)}>
          <FunnelX size={14} />
          <span className="label">{clear}</span>
        </button>
        <div className="filter-body">
          {note && <p className="ed-empty">{note}</p>}
          <SelectField label="Show" value={condition.op} options={conditions} onChange={(op) => setCondition((c) => ({ ...c, op }))} />
          {condition.op ? (
            <>
              {choice?.measured && <SelectField label="By" value={String(condition.measure)} options={measures ?? []} onChange={(v) => setCondition({ ...condition, measure: Number(v) })} />}
              {values > 0 && <TextField autoFocus aria-label="Value" placeholder={values > 1 ? 'From' : 'Value'} value={condition.value} onChange={(e) => setCondition({ ...condition, value: e.currentTarget.value })} />}
              {values > 1 && <TextField aria-label="Second value" placeholder="To" value={condition.value2} onChange={(e) => setCondition({ ...condition, value2: e.currentTarget.value })} />}
            </>
          ) : (
            <>
              <TextField autoFocus icon={<Search size={13} />} aria-label="Search values" placeholder="Search" value={query} onChange={(e) => search(e.currentTarget.value)} />
              <div className="filter-values" role="group" aria-label="Values">
                {found.length > 0 && <Checkbox checked={found.every((i) => picked.has(i.label))} onChange={(on) => toggle(found.map((i) => i.label), on)} label={q ? 'All found' : 'Select all'} />}
                {found.slice(0, LISTED).map((i) => (
                  <Checkbox key={i.label} checked={picked.has(i.label)} onChange={(on) => toggle([i.label], on)} label={<span className="filter-value">{name(i.label)}</span>} />
                ))}
                {!found.length && <p className="ed-empty">No values match</p>}
              </div>
              {found.length > LISTED && <p className="ed-empty">The first {LISTED} of {found.length.toLocaleString()}. Search to find the rest.</p>}
            </>
          )}
          <div className="filter-buttons">
            <Button onClick={onClose}>Cancel</Button>
            <Button variant="primary" disabled={!ready} onClick={apply}>Apply</Button>
          </div>
        </div>
      </div>
    </>,
    document.body,
  )
}

/** Sorting by several columns, first to last. */
export function SortDialog({ plan, col, onSort, onClose }: { plan: SortPlan; col: number; onSort: (keys: SortKey[], header: boolean) => void; onClose: () => void }) {
  const [header, setHeader] = useState(plan.header)
  const first = plan.columns.some(([c]) => c === col) ? col : plan.columns[0][0]
  const [keys, setKeys] = useState<SortKey[]>([{ col: first, desc: false }])
  const options = plan.columns.map(([c, text]) => ({ value: String(c), label: header && text.trim() ? text : `Column ${columnName(c)}` }))
  const change = (i: number, key: Partial<SortKey>) => setKeys(keys.map((k, j) => (j === i ? { ...k, ...key } : k)))
  const unused = plan.columns.find(([c]) => !keys.some((k) => k.col === c))
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div className="sort-dialog" role="dialog" aria-modal="true" aria-label="Sort" onKeyDown={(e) => e.key !== 'Escape' && e.key !== 'Tab' && e.stopPropagation()}>
        <h2>Sort {plan.range}</h2>
        {keys.map((k, i) => (
          <div className="sort-level" key={i}>
            <SelectField label={i ? 'Then by' : 'Sort by'} value={String(k.col)} options={options} onChange={(v) => change(i, { col: Number(v) })} />
            <SelectField
              label={<span className="sr-label">Order</span>}
              value={k.desc ? 'desc' : 'asc'}
              options={[{ value: 'asc', label: 'A to Z, smallest first' }, { value: 'desc', label: 'Z to A, largest first' }]}
              onChange={(v) => change(i, { desc: v === 'desc' })}
            />
            <IconButton label="Remove this column" size="sm" disabled={keys.length === 1} onClick={() => setKeys(keys.filter((_, j) => j !== i))}>
              <Trash2 size={14} />
            </IconButton>
          </div>
        ))}
        <Button disabled={!unused} onClick={() => unused && setKeys([...keys, { col: unused[0], desc: false }])}>
          <Plus size={14} /> Add a column
        </Button>
        <Checkbox checked={header} onChange={setHeader} label="The first row is a header, which stays on top" />
        <div className="filter-buttons">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" onClick={() => onSort(keys, header)}>Sort</Button>
        </div>
      </div>
    </Modal>
  )
}

/** What each SUBTOTAL function is called, as it numbers them. */
export const SUBTOTAL_FUNCTIONS: [number, string][] = [
  [9, 'Sum'],
  [3, 'Count'],
  [1, 'Average'],
  [4, 'Max'],
  [5, 'Min'],
  [6, 'Product'],
  [2, 'Count numbers'],
  [7, 'Standard deviation of a sample'],
  [8, 'Standard deviation'],
  [10, 'Variance of a sample'],
  [11, 'Variance'],
]

/** Adding subtotals to a list, or taking them out. */
export function SubtotalDialog({ plan, col, onAdd, onRemove, onClose }: { plan: SubtotalPlan; col: number; onAdd: (how: Subtotals) => void; onRemove: () => void; onClose: () => void }) {
  const [header, setHeader] = useState(plan.header)
  const [by, setBy] = useState(plan.columns.some(([c]) => c === col) ? col : plan.columns[0][0])
  const [fn, setFn] = useState(9)
  const [columns, setColumns] = useState<number[]>(() => plan.columns.filter(([c, , number]) => number && c !== by).slice(-1).map(([c]) => c))
  const [replace, setReplace] = useState(true)
  const [breaks, setBreaks] = useState(false)
  const [below, setBelow] = useState(!plan.above)
  const name = (c: number, text: string) => (header && text.trim() ? text : `Column ${columnName(c)}`)
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div className="sort-dialog" role="dialog" aria-modal="true" aria-label="Subtotals" onKeyDown={(e) => e.key !== 'Escape' && e.key !== 'Tab' && e.stopPropagation()}>
        <h2>Subtotals in {plan.range}</h2>
        <div className="subtotal-how">
          <SelectField label="For each" value={String(by)} options={plan.columns.map(([c, text]) => ({ value: String(c), label: name(c, text) }))} onChange={(v) => setBy(Number(v))} />
          <SelectField label="Show the" value={String(fn)} options={SUBTOTAL_FUNCTIONS.map(([n, label]) => ({ value: String(n), label }))} onChange={(v) => setFn(Number(v))} />
        </div>
        <div className="filter-values" role="group" aria-label="Columns to add up">
          {plan.columns.map(([c, text]) => (
            <Checkbox key={c} checked={columns.includes(c)} onChange={(on) => setColumns(on ? [...columns, c] : columns.filter((x) => x !== c))} label={<span className="filter-value">{name(c, text)}</span>} />
          ))}
        </div>
        <Checkbox checked={header} onChange={setHeader} label="The first row is a header" />
        {plan.there && <Checkbox checked={replace} onChange={setReplace} label="Replace the subtotals there now" />}
        <Checkbox checked={below} onChange={setBelow} label="Put totals below their rows" />
        <Checkbox checked={breaks} onChange={setBreaks} label="Start each group on a new page" />
        <div className="filter-buttons">
          {plan.there && <Button onClick={onRemove}>Remove all</Button>}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!columns.length} onClick={() => onAdd({ by, function: fn, columns, header, replace: plan.there && replace, breaks, above: !below })}>Add subtotals</Button>
        </div>
      </div>
    </Modal>
  )
}
