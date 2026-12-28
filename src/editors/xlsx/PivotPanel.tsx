// The inspector's blocks for the PivotTable the selected cell is in: its fields and where they go, how
// it looks, and what it does.

import { Calculator, ChevronDown, Funnel, GripVertical, MoreHorizontal, Move, RefreshCw, RefreshCwOff, Search, Trash2 } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import type { PointerEvent as ReactPointerEvent } from 'react'
import { Act, ActGrid } from '../blocks'
import type { MenuEntry } from '../../components/ui'
import { Button, Checkbox, IconButton, PopoverMenu, Section, SelectField, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { SheetsEngine } from '../../engine/sheets/engine'
import type { PivotArea, PivotForm, PivotOp, PivotStyle, PivotView } from '../../engine/sheets/pivot'
import { VALUES } from '../../engine/sheets/pivot'
import { fieldName } from './pivotWords'

/** What the PivotTable controls do. Each says why itself when the engine refuses. */
export interface PivotActions {
  /** Makes changes to one, as one step to undo. */
  change: (view: PivotView, ...ops: PivotOp[]) => void
  refreshAll: () => void
  /** Asks what to add slicers or timelines for: the PivotTable or table that's selected. */
  slicers: () => void
  /** Opens a dialog for a field, a value (by its place), grouping, a calculated field or moving it. */
  open: (dialog: PivotDialog) => void
}

export type PivotDialog =
  | { kind: 'create' | 'move' }
  | { kind: 'field' | 'group'; field: number }
  | { kind: 'value'; value: number }
  | { kind: 'calculated' }
  | { kind: 'item'; field: number; item?: number }

const AREAS: { area: PivotArea; label: string }[] = [
  { area: 'filters', label: 'Filters' },
  { area: 'columns', label: 'Columns' },
  { area: 'rows', label: 'Rows' },
  { area: 'values', label: 'Values' },
]
/** From how many fields on there's a search. */
const MANY = 12

/** One entry of an area: a field, or for the values, the place of one among them. */
type Entry = { area: PivotArea | null; id: number }

const listOf = (view: PivotView, area: PivotArea) => (area === 'values' ? view.values.map((_, i) => i) : view[area])

/** The changes that put an entry in an area, at a place there. */
function moveTo(view: PivotView, from: Entry, area: PivotArea, at: number | null): PivotOp[] {
  if (from.area === 'values') {
    if (area === 'values') return [{ do: 'moveValue', value: from.id, to: at ?? view.values.length }]
    return [{ do: 'place', field: view.values[from.id].field, area, at }, { do: 'removeValue', value: from.id }]
  }
  if (from.id === VALUES && area !== 'rows' && area !== 'columns') return []
  // Out of the rows, but not when it's only counted there too.
  const leaves = area === 'values' && from.area ? [{ do: 'remove', field: from.id }] : []
  return [{ do: 'place', field: from.id, area, at }, ...leaves]
}

const remove = (from: Entry): PivotOp => (from.area === 'values' ? { do: 'removeValue', value: from.id } : { do: 'remove', field: from.id })

export default memo(function PivotPanel({ engine, actions }: { engine: SheetsEngine; actions: PivotActions }) {
  const view = useEngineSelector(engine, (e) => e.pivotAt(), null)
  if (!view) return null
  return <Panel key={`${view.sheet}:${view.name}`} engine={engine} view={view} actions={actions} />
})

function Panel({ engine, view, actions }: { engine: SheetsEngine; view: PivotView; actions: PivotActions }) {
  const change = (...ops: PivotOp[]) => ops.length && actions.change(view, ...ops)
  const [menu, setMenu] = useState<{ x: number; y: number; align: 'end'; items: MenuEntry[]; opener: HTMLElement } | null>(null)
  const openMenu = (el: HTMLElement, items: MenuEntry[]) => {
    const r = el.getBoundingClientRect()
    setMenu({ x: r.right, y: r.bottom + 4, align: 'end', items, opener: el })
  }
  if (view.locked) {
    return (
      <Section title="PivotTable" actions={<span className="block-count">{view.range}</span>}>
        <p className="ed-empty">{view.locked}</p>
      </Section>
    )
  }
  return (
    <>
      <Section title="PivotTable" actions={<span className="block-count">{view.range}</span>}>
        <Typed label="Name" value={view.name} onCommit={(name) => name && change({ do: 'setOptions', patch: { name } })} />
        <Typed label="Data" value={view.source} onCommit={(source) => source && change({ do: 'setSource', source })} />
        <ActGrid fit>
          <Act
            icon={view.live ? <RefreshCw size={15} /> : <RefreshCwOff size={15} />}
            label="Refresh"
            disabled={!view.live}
            title={view.live ? 'Work it out again from the data as it is now' : 'The data isn’t in this workbook, so only Excel can refresh it'}
            onClick={() => change({ do: 'refresh' })}
          />
          <Act icon={<RefreshCw size={15} />} label="Refresh all" title="Refresh every PivotTable in the workbook" onClick={actions.refreshAll} />
          <Act icon={<Move size={15} />} label="Move…" onClick={() => actions.open({ kind: 'move' })} />
          <Act icon={<Funnel size={15} />} label="Slicers…" title="Filter it with buttons, or a timeline of dates" onClick={actions.slicers} />
          <Act icon={<Trash2 size={15} />} label="Delete" title="Delete the PivotTable. Its data stays." onClick={() => change({ do: 'delete' })} />
        </ActGrid>
      </Section>
      <Fields view={view} actions={actions} change={change} openMenu={openMenu} />
      <Design engine={engine} view={view} change={change} />
      <Options view={view} change={change} />
      {menu && <PopoverMenu anchor={menu} items={menu.items} opener={menu.opener} onClose={() => setMenu(null)} />}
    </>
  )
}

/** A text field that takes what's typed when it's left, or on Enter. */
function Typed({ label, value, placeholder, onCommit }: { label: string; value: string; placeholder?: string; onCommit: (text: string) => void }) {
  return (
    <TextField
      key={value}
      label={label}
      defaultValue={value}
      placeholder={placeholder}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Escape') e.currentTarget.value = value
        if (e.key === 'Enter' || e.key === 'Escape') e.currentTarget.blur()
      }}
      onBlur={(e) => {
        const text = e.currentTarget.value.trim()
        if (text === value) return
        onCommit(text)
        // Until it's taken, it says what it did.
        e.currentTarget.value = value
      }}
    />
  )
}

type Change = (...ops: PivotOp[]) => unknown

function Fields({ view, actions, change, openMenu }: { view: PivotView; actions: PivotActions; change: Change; openMenu: (el: HTMLElement, items: MenuEntry[]) => void }) {
  const [query, setQuery] = useState('')
  const { drag, start } = useDrag(view, change)
  const q = query.trim().toLowerCase()
  const fields = view.fields.map((f, i) => ({ f, i })).filter(({ f }) => !q || f.name.toLowerCase().includes(q))
  const used = (i: number) => !!view.fields[i].area || view.values.some((v) => v.field === i)
  const toggle = (i: number, on: boolean) => {
    if (on) return change({ do: 'place', field: i, area: view.fields[i].numeric ? 'values' : 'rows' })
    const values = view.values.flatMap((v, at) => (v.field === i ? [{ do: 'removeValue', value: at }] : []))
    return change(...values.reverse(), ...(view.fields[i].area ? [{ do: 'remove', field: i }] : []))
  }
  const groupItems = (i: number): MenuEntry[] => {
    const f = view.fields[i]
    if (f.formula || !(f.area === 'rows' || f.area === 'columns')) return []
    return [
      ...(f.numeric || f.dates || (f.groups && f.groups.of !== 'items') ? [{ label: 'Group…', separatorBefore: true, onSelect: () => actions.open({ kind: 'group', field: i }) }] : []),
      ...(f.groups ? [{ label: 'Ungroup', onSelect: () => change({ do: 'ungroup', field: i }) }] : []),
      ...(f.groups ? [] : [{ label: 'Add a calculated item…', onSelect: () => actions.open({ kind: 'item', field: i }) }]),
    ]
  }
  const placeItems = (from: Entry): MenuEntry[] =>
    AREAS.filter(({ area }) => area !== from.area && !(from.id === VALUES && from.area !== 'values' && (area === 'values' || area === 'filters')))
      .filter(({ area }) => area === 'values' || !view.fields[from.area === 'values' ? view.values[from.id].field : from.id]?.formula)
      .map(({ area, label }) => ({ label: from.area ? `Move to ${label.toLowerCase()}` : `Add to ${label.toLowerCase()}`, onSelect: () => change(...moveTo(view, from, area, null)) }))
  const entryItems = (from: Entry, at: number, count: number): MenuEntry[] => {
    const area = from.area!
    const step = (to: number) => change(...moveTo(view, from, area, to))
    return [
      ...(from.area === 'values' ? [{ label: 'Value settings…', onSelect: () => actions.open({ kind: 'value', value: from.id }) }] : from.id === VALUES ? [] : [{ label: 'Field settings…', onSelect: () => actions.open({ kind: 'field', field: from.id }) }]),
      ...(from.area === 'values' || from.id === VALUES ? [] : groupItems(from.id)),
      { label: 'Move up', separatorBefore: true, disabled: at === 0, onSelect: () => step(at - 1) },
      { label: 'Move down', disabled: at === count - 1, onSelect: () => step(at + 1) },
      ...placeItems(from),
      ...(from.id === VALUES && from.area !== 'values' ? [] : [{ label: 'Remove', danger: true, separatorBefore: true, onSelect: () => change(remove(from)) }]),
    ]
  }
  return (
    <>
      <Section
        title="Fields"
        actions={
          <IconButton label="Calculated fields…" size="sm" onClick={() => actions.open({ kind: 'calculated' })}>
            <Calculator size={14} />
          </IconButton>
        }
      >
        {view.fields.length > MANY && <TextField icon={<Search size={13} />} aria-label="Search fields" placeholder="Search" value={query} onChange={(e) => setQuery(e.currentTarget.value)} onKeyDown={(e) => e.stopPropagation()} />}
        <div className="pivot-fields">
          {fields.map(({ f, i }) => (
            <div key={i} className="pivot-field" onPointerDown={(e) => start(e, { area: null, id: i }, f.name)}>
              <Checkbox checked={used(i)} onChange={(on) => toggle(i, on)} label={<span className="filter-value" title={f.source ? `${f.source} in the data` : undefined}>{f.name}</span>} />
              <IconButton label={`Where ${f.name} goes`} size="sm" aria-haspopup="menu" onClick={(e) => openMenu(e.currentTarget, placeItems({ area: null, id: i }))}>
                <MoreHorizontal size={14} />
              </IconButton>
            </div>
          ))}
          {!fields.length && <p className="ed-empty">No fields match</p>}
        </div>
      </Section>
      <Section title="Layout">
        {AREAS.map(({ area, label }) => {
          const list = listOf(view, area)
          return (
            <div key={area} className={`pivot-area ${drag?.area === area ? 'over' : ''}`} data-pivot-area={area} role="group" aria-label={label}>
              <span className="pivot-area-name">{label}</span>
              {list.map((id, at) => {
                const name = area === 'values' ? view.values[id].name : fieldName(view, id)
                const from = { area, id }
                return (
                  <Act
                    key={`${id}:${name}`}
                    data-pivot-entry=""
                    className={`wide ${drag?.area === area && drag.at === at ? 'before' : ''} ${drag?.from.area === area && drag.from.id === id ? 'dragging' : ''}`}
                    icon={<GripVertical size={14} />}
                    label={name}
                    title={name}
                    aria-haspopup="menu"
                    end={<ChevronDown size={13} />}
                    onPointerDown={(e) => start(e, from, name)}
                    onClick={(e) => openMenu(e.currentTarget, entryItems(from, at, list.length))}
                  />
                )
              })}
              {drag?.area === area && list.length > 0 && drag.at === list.length && <div className="pivot-drop" />}
              {!list.length && <p className="ed-empty">Drag fields here</p>}
            </div>
          )
        })}
      </Section>
      {drag && (
        <div className="pivot-ghost" style={{ left: drag.x + 10, top: drag.y + 8 }}>
          {drag.name}
        </div>
      )}
    </>
  )
}

interface Drag {
  from: Entry
  name: string
  x: number
  y: number
  /** Where it would go. Dropped anywhere else, an entry is taken out. */
  area: PivotArea | null
  at: number
}

/** Dragging fields into the areas, between them, and out. */
function useDrag(view: PivotView, change: Change) {
  const [drag, setDrag] = useState<Drag | null>(null)
  const stop = useRef<(() => void) | null>(null)
  const now = useRef({ view, change })
  now.current = { view, change }
  useEffect(() => () => stop.current?.(), [])
  const start = (e: ReactPointerEvent<HTMLElement>, from: Entry, name: string) => {
    if (e.button !== 0) return
    const [x0, y0] = [e.clientX, e.clientY]
    let last: Drag | null = null
    const move = (ev: PointerEvent) => {
      if (!last && Math.hypot(ev.clientX - x0, ev.clientY - y0) < 5) return
      ev.preventDefault()
      const el = document.elementFromPoint(ev.clientX, ev.clientY)?.closest<HTMLElement>('[data-pivot-area]')
      const area = (el?.dataset.pivotArea as PivotArea | undefined) ?? null
      const entries = el ? [...el.querySelectorAll<HTMLElement>('[data-pivot-entry]')] : []
      const at = entries.filter((b) => {
        const r = b.getBoundingClientRect()
        return ev.clientY > r.top + r.height / 2
      }).length
      setDrag((last = { from, name, x: ev.clientX, y: ev.clientY, area, at }))
    }
    const end = (ev: Event) => {
      stop.current?.()
      if (!last || ev.type !== 'pointerup') return
      // The click that ends it isn't one on what's under it.
      const swallow = (c: MouseEvent) => (c.stopPropagation(), c.preventDefault())
      window.addEventListener('click', swallow, { capture: true, once: true })
      setTimeout(() => window.removeEventListener('click', swallow, true))
      const { view, change } = now.current
      if (!last.area) {
        if (from.area && !(from.id === VALUES && from.area !== 'values')) change(remove(from))
        return
      }
      // Taking it out from before there moves the rest up.
      const own = from.area === last.area ? listOf(view, last.area).indexOf(from.id) : -1
      const at = own >= 0 && own < last.at ? last.at - 1 : last.at
      if (own !== at || own < 0) change(...moveTo(view, from, last.area, at))
    }
    const key = (ev: KeyboardEvent) => ev.key === 'Escape' && (ev.stopPropagation(), stop.current?.())
    stop.current = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
      window.removeEventListener('keydown', key, true)
      stop.current = null
      setDrag(null)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', end)
    window.addEventListener('pointercancel', end)
    window.addEventListener('keydown', key, true)
  }
  return { drag, start }
}

const FORMS: { value: PivotForm; label: string }[] = [
  { value: 'compact', label: 'Compact' },
  { value: 'outline', label: 'Outline' },
  { value: 'tabular', label: 'Tabular' },
]

/** A small picture of a table in a style. */
const StylePicture = memo(function StylePicture({ style }: { style: PivotStyle }) {
  const look = ([fill, color]: [string | null, string | null]) => ({ background: fill ?? undefined, color: color ?? undefined })
  return (
    <table className="ed-table-picture" aria-hidden="true">
      <tbody>
        {([style.header, style.body, style.body, style.total] as const).map((part, r) => (
          <tr key={r}>
            {[0, 1, 2].map((c) => (
              <td key={c} style={{ ...look(part), ...(style.line && (r === 0 ? { borderBottom: `1px solid ${style.line}` } : r === 3 ? { borderTop: `1px solid ${style.line}` } : {})) }} />
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
})

function Design({ engine, view, change }: { engine: SheetsEngine; view: PivotView; change: Change }) {
  const [styles, setStyles] = useState<PivotStyle[] | null>(null)
  const o = view.options
  const set = (patch: Record<string, unknown>) => change({ do: 'setOptions', patch })
  // What the fields in the table say, when they all say the same.
  const inner = [...view.rows, ...view.columns].filter((f) => f !== VALUES).map((f) => view.fields[f])
  const every = (is: (f: (typeof inner)[number]) => boolean) => inner.length > 0 && inner.every(is)
  const subtotals = !inner.length ? 'top' : every((f) => !f.subtotals) ? 'none' : every((f) => f.subtotals && f.onTop) ? 'top' : every((f) => f.subtotals && !f.onTop) ? 'bottom' : null
  const checks: [string, boolean, Record<string, unknown>][] = [
    ['Total row', o.grandRows, { grandRows: !o.grandRows }],
    ['Total column', o.grandColumns, { grandColumns: !o.grandColumns }],
    ['First column', o.rowHeaders, { rowHeaders: !o.rowHeaders }],
    ['Header row', o.columnHeaders, { columnHeaders: !o.columnHeaders }],
    ['Row bands', o.rowStripes, { rowStripes: !o.rowStripes }],
    ['Column bands', o.columnStripes, { columnStripes: !o.columnStripes }],
    ['Repeat labels', every((f) => f.repeat), { repeat: !every((f) => f.repeat) }],
    ['Blank rows', every((f) => f.blankRows), { blankRows: !every((f) => f.blankRows) }],
  ]
  const shown = o.style.replace(/^PivotStyle/, '').replace(/(\d+)$/, ' $1') || 'No style'
  return (
    <Section title="Design" collapsible>
      <Button block aria-expanded={!!styles} aria-label={`PivotTable style: ${shown}`} onClick={() => setStyles(styles ? null : engine.pivotStyles())}>
        <span className="btn-label">{shown}</span>
        <ChevronDown size={14} />
      </Button>
      {styles && (
        <div className="table-looks ed-table-looks" role="group" aria-label="PivotTable styles">
          {styles.map((s) => (
            <button key={s.name} type="button" title={s.name} aria-label={s.name} aria-pressed={s.name === o.style} className={`table-look ${s.name === o.style ? 'on' : ''}`} onClick={() => set({ style: s.name === o.style ? '' : s.name })}>
              <StylePicture style={s} />
            </button>
          ))}
        </div>
      )}
      <SelectField label="Form" value={o.form} options={FORMS} onChange={(form) => set({ form })} />
      <SelectField
        label="Subtotals"
        value={subtotals}
        placeholder="Mixed"
        options={[{ value: 'none', label: 'None' }, { value: 'top', label: 'Above their rows' }, { value: 'bottom', label: 'Below their rows' }]}
        onChange={(v) => set({ subtotals: v !== 'none', ...(v === 'none' ? {} : { onTop: v === 'top' }) })}
      />
      <div className="grid-2">
        {checks.map(([label, on, patch]) => (
          <Checkbox key={label} label={label} checked={on} onChange={() => set(patch)} />
        ))}
      </div>
    </Section>
  )
}

function Options({ view, change }: { view: PivotView; change: Change }) {
  const o = view.options
  const set = (patch: Record<string, unknown>) => change({ do: 'setOptions', patch })
  return (
    <Section title="Options" collapsible defaultOpen={false}>
      <Typed label="Empty cells" value={o.emptyText} placeholder="Nothing" onCommit={(emptyText) => set({ emptyText })} />
      <Typed label="Errors" value={o.errorText} placeholder="As they are" onCommit={(errorText) => set({ errorText })} />
      <Checkbox label="Fit columns to what’s in them" checked={o.fitColumns} onChange={(fitColumns) => set({ fitColumns })} />
      <Checkbox label="Refresh when the workbook opens" checked={o.refreshOnOpen} onChange={(refreshOnOpen) => set({ refreshOnOpen })} />
      <Checkbox label="Merge and center labels" checked={o.mergeLabels} onChange={(mergeLabels) => set({ mergeLabels })} />
      <Checkbox label="Field names and filter buttons" checked={o.showHeaders} onChange={(showHeaders) => set({ showHeaders })} />
      <Checkbox label="Buttons that fold items" checked={o.showButtons} onChange={(showButtons) => set({ showButtons })} />
    </Section>
  )
}
