// The inspector for the sparklines in the selected cells. A change is for their whole group, as in Excel.

import { Group, Trash2, Ungroup } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Act, ActGrid } from '../blocks'
import { Checkbox, ColorField, IconButton, NumberField, Section, Segmented, SelectField, TextField } from '../../components/ui'
import type { SheetsEngine } from '../../engine/sheets/engine'
import { useEngineSelector } from '../../engine/selector'
import type { SparkLimit, SparkMark, SparkOp, SparkPatch } from '../../engine/sheets/sparks'
import { SPARK_KINDS } from './SparkDialog'

const MARKS: { mark: SparkMark; label: string }[] = [
  { mark: 'high', label: 'High point' },
  { mark: 'low', label: 'Low point' },
  { mark: 'first', label: 'First point' },
  { mark: 'last', label: 'Last point' },
  { mark: 'negative', label: 'Negative' },
  { mark: 'markers', label: 'All points' },
]
const BLANKS = [
  { value: 'gap', label: 'Gap' },
  { value: 'zero', label: 'Zero' },
  { value: 'span', label: 'Joined by the line' },
]
const LIMITS = [
  { value: 'own', label: 'Its own' },
  { value: 'group', label: 'Same for all' },
  { value: 'set', label: 'Set value' },
]

/** `onChange` gives why it can't, if it can't. */
export default function SparkPanel({ engine, onChange }: { engine: SheetsEngine; onChange: (op: SparkOp) => string | null }) {
  const [, setReady] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => void engine.loadCommands().then(() => setReady(true), () => setError('Check your connection and try again.')), [engine])
  const at = useEngineSelector(engine, (e) => `${e.revision}:${e.cell?.address}`, '')
  useEffect(() => setError(null), [at])
  const view = engine.sparksAt()
  if (!view) return error ? <Section title="Sparklines"><p className="ed-empty">{error}</p></Section> : null
  const range = engine.range
  const run = (op: SparkOp) => setError(onChange(op))
  const set = (patch: SparkPatch) => run({ spark: 'set', range, patch })
  const color = (name: string) => view.colors.find(([n]) => n === name)?.[1] ?? null
  const line = view.kind === 'line'
  const place = (label: string, value: string | null, move: (now: string) => SparkOp) => (
    <TextField
      key={value}
      label={label}
      aria-label={label}
      defaultValue={value ?? ''}
      placeholder="Several places"
      onKeyDown={(e) => {
        if (e.key === 'Enter') e.currentTarget.blur()
        e.stopPropagation()
      }}
      onBlur={(e) => {
        const now = e.currentTarget.value.trim()
        if (now && now !== value) run(move(now))
      }}
    />
  )
  const limit = (label: string, key: 'min' | 'max') => {
    const now: SparkLimit = view[key]
    const fixed = typeof now === 'number'
    return (
      <div className={fixed ? 'ed-pair' : undefined}>
        <SelectField label={label} value={fixed ? 'set' : now} options={LIMITS} onChange={(v) => set({ [key]: v === 'set' ? 0 : v })} />
        {fixed && <NumberField label="Value" value={now} precision={6} onCommit={(v) => set({ [key]: v })} />}
      </div>
    )
  }
  return (
    <Section
      title="Sparklines"
      actions={
        <IconButton label="Delete sparklines" size="sm" onClick={() => run({ spark: 'clear', range })}>
          <Trash2 size={14} />
        </IconButton>
      }
    >
      <Segmented value={view.kind} options={SPARK_KINDS} onChange={(kind) => set({ kind })} />
      <div className="ed-pair">
        {place('Data', view.data, (data) => ({ spark: 'move', range, data, to: view.to ?? '' }))}
        {place('Cells', view.to, (to) => ({ spark: 'move', range, data: view.data ?? '', to }))}
      </div>
      {error && <p className="ed-empty" role="alert">{error}</p>}
      <div className="chart-series-row">
        <span>{line ? 'Line' : 'Columns'}</span>
        <ColorField value={color('series')} onChange={(series) => set({ colors: { series } })} />
      </div>
      {line && <NumberField label="Weight" suffix="pt" value={view.weight} min={0.25} max={6} step={0.25} precision={2} onCommit={(weight) => set({ weight })} />}
      {MARKS.filter((m) => line || m.mark !== 'markers').map(({ mark, label }) => (
        <div key={mark} className="chart-series-row">
          <Checkbox label={label} checked={view.marks.includes(mark)} onChange={(on) => set({ marks: { [mark]: on } })} />
          {view.marks.includes(mark) && <ColorField value={color(mark)} onChange={(hex) => set({ colors: { [mark]: hex } })} />}
        </div>
      ))}
      <div className="chart-series-row">
        <Checkbox label="Axis" checked={view.axis} onChange={(axis) => set({ axis })} />
        {view.axis && <ColorField value={color('axis')} onChange={(axis) => set({ colors: { axis } })} />}
      </div>
      {view.kind !== 'winLoss' && limit('Lowest', 'min')}
      {view.kind !== 'winLoss' && limit('Highest', 'max')}
      <SelectField label="Empty cells" value={view.blanks} options={BLANKS.filter((b) => line || b.value !== 'span' || view.blanks === 'span')} onChange={(v) => set({ blanks: v as 'gap' })} />
      <Checkbox label="Show hidden cells" checked={view.hidden} onChange={(hidden) => set({ hidden })} />
      <ActGrid>
        <Act icon={<Group size={15} />} label="Group" title="Make the ones in the selected cells look the same" disabled={range.r0 === range.r1 && range.c0 === range.c1} onClick={() => run({ spark: 'group', range, together: true })} />
        <Act icon={<Ungroup size={15} />} label="Ungroup" title="Change the ones in the selected cells on their own" disabled={view.count < 2} onClick={() => run({ spark: 'group', range, together: false })} />
      </ActGrid>
    </Section>
  )
}
