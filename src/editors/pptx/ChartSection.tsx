import { Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import type { MenuEntry } from '../../components/ui'
import { ColorField, IconButton, PopoverMenu, Section, SelectField } from '../../components/ui'
import type { ChartInfo, ChartTable, SlidesEngine } from '../../engine/slides/engine'
import { showError } from '../../lib/platform'
import { useTabbedSidebars } from '../../state/settings'
import { Act, ActGrid, PickDot } from '../blocks'
import { CHART_KINDS, pasted, tableOf, withoutRow, withRow, withSeries, type DataCell } from './chartKinds'
import { TextEntry } from './TextEntry'

const LEGENDS = [
  { value: 'none', label: 'None' },
  { value: 'bottom', label: 'Bottom' },
  { value: 'right', label: 'Right' },
  { value: 'top', label: 'Top' },
  { value: 'left', label: 'Left' },
]

export function ChartMenu({
  anchor,
  engine,
  onClose,
}: {
  anchor: { x: number; y: number }
  engine: SlidesEngine
  onClose: () => void
}) {
  return (
    <PopoverMenu
      anchor={anchor}
      onClose={onClose}
      items={CHART_KINDS.map<MenuEntry>(({ kind, grouping, label }) => ({
        label,
        onSelect: () => {
          if (engine.commandsHere) engine.run({ cmd: 'insertChart', kind, grouping })
          else void engine.loadCommands().then(() => !engine.disposed && engine.run({ cmd: 'insertChart', kind, grouping }))
        },
      }))}
    />
  )
}

export function ChartSection({ engine, id, chart }: { engine: SlidesEngine; id: number; chart: ChartInfo }) {
  const tabbed = useTabbedSidebars()
  const [selected, setSelected] = useState(0)
  const series = Math.min(selected, chart.series.length - 1)
  const current = chart.series[series]
  const [page, setPage] = useState(0)
  const size = 50
  const pages = Math.ceil(current.values.length / size)
  const start = Math.max(0, Math.min(page, pages - 1)) * size
  const edit = (field: string, value: string, point = 0) => {
    const cmd = { cmd: 'editChart', id, edit: { series, field, value, point } }
    if (engine.commandsHere) engine.run(cmd)
    else void engine.loadCommands().then(() => !engine.disposed && engine.run(cmd))
  }
  const setTable = (change: (table: ChartTable) => ChartTable) => {
    const cmd = { cmd: 'editChart', id, edit: { field: 'table', value: JSON.stringify(change(tableOf(chart))) } }
    if (engine.commandsHere) engine.run(cmd)
    else void engine.loadCommands().then(() => !engine.disposed && engine.run(cmd))
  }
  const hasLabels = current.categories.length > 0
  const groups = chart.groups ?? []
  const bubbles = current.sizes.length > 0
  const kind = CHART_KINDS.findIndex((k) => k.kind === chart.kind && k.grouping === chart.grouping)
  /** Cells copied from a spreadsheet go in from the one they're pasted in on. */
  const paste = (row: number, what: DataCell['what'] = 'value') => (e: React.ClipboardEvent) => {
    const text = e.clipboardData.getData('text/plain')
    if (!chart.grows || !/[\t\n]/.test(text.trim())) return
    e.preventDefault()
    const next = pasted(tableOf(chart), { row, what, series }, text, current.numeric, chart.growsSeries)
    if (next) setTable(() => next)
    else void showError('Some of what was copied isn’t a number.', 'Couldn’t paste')
  }
  const removeSeries = () => setTable((t) => ({ ...t, series: t.series.filter((_, i) => i !== series) }))
  const addSeries = (
    <Act
      icon={<Plus size={15} />}
      label="Add series"
      onClick={() => {
        setTable(withSeries)
        setSelected(chart.series.length)
      }}
    />
  )
  return (
    <Section title="Chart">
      {chart.grows && !chart.newer && (
        <SelectField
          label="Type"
          value={kind < 0 ? null : String(kind)}
          options={CHART_KINDS.map((k, i) => ({ value: String(i), label: k.label }))}
          onChange={(value) => setTable((table) => ({ ...table, kind: CHART_KINDS[Number(value)].kind, grouping: CHART_KINDS[Number(value)].grouping }))}
        />
      )}
      <TextEntry label="Chart title" value={chart.title} commit={(value) => edit('title', value)} />
      {chart.axes && (
        <div className="grid-2">
          <TextEntry label={tabbed || chart.kind === 'scatter' ? 'X axis title' : 'Category axis title'} value={chart.axes[0]} commit={(value) => edit('categoryTitle', value)} />
          <TextEntry label={tabbed || chart.kind === 'scatter' ? 'Y axis title' : 'Value axis title'} value={chart.axes[1]} commit={(value) => edit('valueTitle', value)} />
        </div>
      )}
      {chart.kind && <SelectField label="Legend" value={chart.legend ?? 'none'} options={LEGENDS} onChange={(value) => edit('legend', value)} />}
      {chart.series.length > 1 && (
        <div className={tabbed && chart.growsSeries ? 'ed-style-row' : undefined}>
          <SelectField
            label="Series"
            value={String(series)}
            options={chart.series.map((s, i) => ({ value: String(i), label: s.name || `Series ${i + 1}` }))}
            onChange={(value) => {
              setSelected(Number(value))
              setPage(0)
            }}
          />
          {tabbed && chart.growsSeries && (
            <IconButton label="Delete series" onClick={removeSeries}>
              <Trash2 size={15} />
            </IconButton>
          )}
        </div>
      )}
      <div className="grid-2" key={series}>
        <TextEntry label="Series name" value={current.name} commit={(value) => edit('name', value)} onPaste={paste(-1)} />
        <ColorField label="Series color" value={current.color} onChange={(hex) => edit('color', hex)} />
      </div>
      {!tabbed && chart.growsSeries && (
        <ActGrid>
          {addSeries}
          <Act icon={<Trash2 size={15} />} label="Delete series" disabled={chart.series.length < 2} onClick={removeSeries} />
        </ActGrid>
      )}
      {pages > 1 && (
        <SelectField
          label="Points"
          value={String(start / size)}
          options={Array.from({ length: pages }, (_, i) => ({
            value: String(i),
            label: `${i * size + 1} to ${Math.min(current.values.length, (i + 1) * size)}`,
          }))}
          onChange={(value) => setPage(Number(value))}
        />
      )}
      <div className="pptx-chart-data" key={`data${series}-${start}`}>
        <div className="row faint">
          {groups.map((_, g) => (
            <span key={g}>Group</span>
          ))}
          <span>{hasLabels ? (current.numeric ? 'X' : 'Category') : 'Point'}</span>
          <span>{current.numeric ? 'Y' : 'Value'}</span>
          {bubbles && <span>Size</span>}
          {!!current.colors.length && <span className="pptx-point-color" />}
          {chart.grows && <span className="pptx-point-delete" />}
        </div>
        {current.values.slice(start, start + size).map((v, index) => {
          const i = start + index
          return (
            <div key={i} className="row">
              {groups.map((group, g) =>
                !chart.grows ? (
                  <span key={g}>{group[i] ?? ''}</span>
                ) : (
                  <TextEntry
                    key={g}
                    label={`Group ${i + 1}`}
                    value={group[i] ?? ''}
                    commit={(text) => setTable((t) => ({ ...t, groups: t.groups?.map((was, n) => (n === g ? was.map((old, r) => (r === i ? text : old)) : was)) }))}
                  />
                ),
              )}
              {i < current.categories.length ? (
                <TextEntry label={`Category ${i + 1}`} numeric={current.numeric} value={current.categories[i]} commit={(text) => edit('category', text, i)} onPaste={paste(i, 'x')} />
              ) : (
                <span>{i + 1}</span>
              )}
              <TextEntry label={`Value ${i + 1}`} numeric value={String(v ?? '')} commit={(text) => edit('value', text, i)} onPaste={paste(i)} />
              {bubbles && <TextEntry label={`Size ${i + 1}`} numeric value={current.sizes[i] ?? ''} commit={(text) => edit('size', text, i)} onPaste={paste(i, 'size')} />}
              {current.colors[i] && (
                <PickDot label={`Point ${i + 1} color`} title={current.colors[i]} picked={false} value={current.colors[i].replace('#', '')} onChange={(hex) => edit('pointColor', `#${hex}`, i)} />
              )}
              {chart.grows && (
                <IconButton label={`Delete row ${i + 1}`} size="sm" disabled={current.values.length < 2} onClick={() => setTable((t) => withoutRow(t, i))}>
                  <Trash2 size={13} />
                </IconButton>
              )}
            </div>
          )
        })}
      </div>
      {chart.grows && (
        <ActGrid columns={tabbed && chart.growsSeries ? 2 : 1}>
          <Act
            icon={<Plus size={15} />}
            label="Add row"
            onClick={() => {
              setTable((t) => withRow(t, current.numeric))
              setPage(Math.floor(current.values.length / size))
            }}
          />
          {tabbed && chart.growsSeries && addSeries}
        </ActGrid>
      )}
    </Section>
  )
}
