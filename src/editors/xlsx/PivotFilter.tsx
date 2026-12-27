// The menu under a PivotTable's filter button: sort a field, or pick which of its items show.

import { useState } from 'react'
import { SelectField } from '../../components/ui'
import type { SheetsEngine } from '../../engine/sheets/engine'
import type { PivotMark, PivotView } from '../../engine/sheets/pivot'
import type { PivotActions } from './PivotPanel'
import { filterChoices } from './pivotWords'
import { FilterBox } from './SortFilter'

export default function PivotFilter({ engine, mark, anchor, actions, onClose }: { engine: SheetsEngine; mark: PivotMark; anchor: { x: number; y: number }; actions: PivotActions; onClose: () => void }) {
  const [view] = useState<PivotView | null>(() => engine.pivotNamed(engine.state.sheet, mark.table))
  const [field, setField] = useState(mark.fields?.[0] ?? 0)
  const [sortBy, setSortBy] = useState<number | null>()
  const f = view?.fields[field]
  if (!view || !f) return null
  const items = engine.pivotItems(view.sheet, view.name, field)
  const change = (...ops: { do: string; [key: string]: unknown }[]) => actions.change(view, ...ops)
  const now = f.filter
  // One over the table has nothing to put in order.
  const byValue = (f.area === 'rows' || f.area === 'columns') && view.values.length > 0
  const by = sortBy ?? f.sort?.by ?? null
  const fields = mark.fields ?? []
  return (
    <FilterBox
      key={field}
      title={f.name}
      anchor={anchor}
      head={(fields.length > 1 || byValue) && (
        <>
          {fields.length > 1 && <SelectField label="Field" value={String(field)} options={fields.map((i) => ({ value: String(i), label: view.fields[i].name }))} onChange={(v) => (setField(Number(v)), setSortBy(undefined))} />}
          {byValue && <SelectField label="Sort by" value={by === null ? '' : String(by)} options={[{ value: '', label: f.name }, ...view.values.map((v, i) => ({ value: String(i), label: v.name }))]} onChange={(v) => setSortBy(v ? Number(v) : null)} />}
        </>
      )}
      items={items}
      numeric={((f.numeric || f.dates) && !f.groups) || (byValue && by !== null)}
      active={f.filtered}
      clear="Clear this field’s filter"
      conditions={filterChoices(view, f)}
      condition={now ? { op: now.kind === 'count' && now.bottom ? 'countBottom' : now.kind, value: now.first ?? '', value2: now.second ?? '', measure: now.value ?? 0 } : null}
      measures={view.values.map((v, i) => ({ value: String(i), label: v.name }))}
      onSort={(down) => change({ do: 'sort', field, down, by })}
      onClear={() => change({ do: 'clearFilters', field })}
      onPick={(off) => change({ do: 'filter', field, filter: null }, { do: 'pick', field, hidden: items.filter((i) => off.includes(i.label)).map((i) => i.item) })}
      onCondition={({ op, value, value2, measure }) =>
        change({ do: 'pick', field, hidden: [] }, { do: 'filter', field, filter: { kind: op === 'countBottom' ? 'count' : op, first: value, second: value2, value: measure, bottom: op === 'countBottom' } })
      }
      onClose={onClose}
    />
  )
}
