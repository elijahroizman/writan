// The inspector for a selected chart: its kind, title, cells, colors and legend, and each series' kind,
// trendlines and error bars.

import { Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { AltTextSection } from '../AltText'
import { BlockRow, InspectorBlocks } from '../blocks'
import { Checkbox, ColorField, IconButton, NumberField, Section, Segmented, SelectField, Switch, TextField } from '../../components/ui'
import type { ChartGrouping, ChartKind, ChartView, ErrorBars, Trendline } from '../../engine/sheets/engine'
import { typeOf, type ChartType } from '../../engine/sheets/chartParts'
import { useTabbedSidebars } from '../../state/settings'
import { kindsFor, needsOf } from './chartKinds'

const LEGENDS = [
  { value: 'none', label: 'No legend' },
  { value: 'right', label: 'Legend right' },
  { value: 'bottom', label: 'Legend below' },
  { value: 'top', label: 'Legend above' },
  { value: 'left', label: 'Legend left' },
]
const SERIES_KINDS = [
  { value: 'column', label: 'Column' },
  { value: 'line', label: 'Line' },
  { value: 'area', label: 'Area' },
  { value: 'scatter', label: 'Scatter' },
]
const VARIANTS: Partial<Record<ChartKind, { value: string; label: string }[]>> = {
  pie: [
    { value: 'plain', label: 'Pie' },
    { value: 'pieOfPie', label: 'Pie of pie' },
    { value: 'barOfPie', label: 'Bar of pie' },
  ],
  radar: [
    { value: 'plain', label: 'Lines' },
    { value: 'markers', label: 'Markers' },
    { value: 'filled', label: 'Filled' },
  ],
  bubble: [
    { value: 'plain', label: 'Flat' },
    { value: 'shaded', label: '3-D' },
  ],
}
const SURFACES = [
  { value: 'plain', label: '3-D surface' },
  { value: 'wireframe', label: '3-D wireframe' },
  { value: 'contour', label: 'Contour' },
  { value: 'wireContour', label: 'Contour wireframe' },
]
const TRENDS = [
  { value: 'linear', label: 'Linear' },
  { value: 'exponential', label: 'Exponential' },
  { value: 'logarithmic', label: 'Logarithmic' },
  { value: 'polynomial', label: 'Polynomial' },
  { value: 'power', label: 'Power' },
  { value: 'movingAverage', label: 'Moving average' },
]
const AMOUNTS = [
  { value: 'fixed', label: 'Fixed amount' },
  { value: 'percent', label: 'Percentage' },
  { value: 'deviation', label: 'Standard deviations' },
  { value: 'standardError', label: 'Standard error' },
  { value: 'custom', label: 'From cells' },
]
const SIDES = [
  { value: 'both', label: 'Both ways' },
  { value: 'plus', label: 'Plus' },
  { value: 'minus', label: 'Minus' },
]
const stackings = (kind: ChartKind): { value: ChartGrouping; label: string }[] => [
  { value: 'standard', label: kind === 'column' || kind === 'bar' ? 'Side by side' : 'Overlapping' },
  { value: 'stacked', label: 'Stacked' },
  { value: 'percentStacked', label: '100%' },
]
const stacks = (kind: ChartKind) => ['column', 'bar', 'line', 'area'].includes(kind)
const combines = (kind: ChartKind) => SERIES_KINDS.some((k) => k.value === kind)
const hasX = (kind: ChartKind) => kind === 'scatter' || kind === 'bubble'

/** A field that takes what's typed on Enter or when it's left, if it changed. */
function Entry({ label, value, placeholder, name, title, commit }: { label: string; value: string; placeholder?: string; name?: string; title?: string; commit: (value: string) => void }) {
  return (
    <TextField
      key={value}
      label={label}
      defaultValue={value}
      placeholder={placeholder}
      aria-label={name ?? label}
      title={title}
      onKeyDown={(e) => {
        if (e.key === 'Enter') e.currentTarget.blur()
        e.stopPropagation()
      }}
      onBlur={(e) => {
        const now = e.currentTarget.value.trim()
        if (now !== value) commit(now)
      }}
    />
  )
}

type Patch = Record<string, unknown>

/** `onChange` says whether the chart took the change. */
export default function ChartPanel({ chart, onChange, onDelete }: { chart: ChartView; onChange: (patch: Patch) => boolean; onDelete: () => void }) {
  const tabbed = useTabbedSidebars()
  const [selected, setSelected] = useState(0)
  const [refused, setRefused] = useState<ChartType | null>(null)
  const type = typeOf(chart)
  const pie = chart.kind === 'pie' || chart.kind === 'doughnut'
  const index = Math.min(selected, chart.series.length - 1)
  const series = chart.series[index]
  const several = chart.series.length > 1
  const change = (patch: Patch) => setSeries({ ...patch, index })
  const setSeries = (patch: Patch) => onChange({ series: patch })
  const colorOf = (i: number) => (chart.series[i].color ?? chart.palette[(chart.series[i].look?.index ?? i) % chart.palette.length] ?? '').replace('#', '')
  // A bar chart's value axis runs along the bottom, so its X axis is the value one.
  const bar = chart.kind === 'bar'
  const axisField = (label: string, title: string | null, key: 'catTitle' | 'valTitle' | 'secondTitle') => (
    <Entry label={label} name={`${label} title`} value={title ?? ''} placeholder="No title" commit={(v) => onChange({ [key]: v })} />
  )
  // Lines can be fitted to what isn't stacked, and points marked with how far off they may be.
  const fits = !!series && ((stacks(series.kind) && series.grouping === 'standard') || hasX(series.kind))
  const trends = series?.trends ?? []
  const errors = series?.errors ?? []
  const setTrends = (trends: Trendline[]) => change({ trends })
  const setErrors = (errors: ErrorBars[]) => change({ errors })
  const barred = !!series && (stacks(series.kind) || hasX(series.kind) || series.kind === 'stock')
  const ways = series && hasX(series.kind) ? [false, true] : [false]
  const free = ways.filter((x) => !errors.some((e) => e.x === x))
  const of = several ? <span className="block-count">{series?.name}</span> : null
  return (
    <InspectorBlocks
      kind="xlsx"
      blocks={{
        [tabbed ? 'chart-type' : 'chart']: (
          <>
            <Section
              title="Chart"
              actions={
                <IconButton label="Delete chart" size="sm" onClick={onDelete}>
                  <Trash2 size={14} />
                </IconButton>
              }
            >
              <SelectField
                label="Chart type"
                value={type}
                options={kindsFor(chart.pivot).map((k) => ({ value: k.kind, label: k.label }))}
                placeholder="Pick a type"
                onChange={(v) => {
                  const kind = v as ChartType
                  setRefused(onChange(kind === 'combo' ? { combine: true } : { kind }) ? null : kind)
                }}
              />
              {refused && <p className="ed-empty" role="status">{needsOf(refused)}</p>}
              {type === 'other' && <p className="ed-empty">This kind of chart isn’t drawn here. Picking a type replaces it.</p>}
              {stacks(chart.kind) && type !== 'combo' && type !== 'stock' && <Segmented value={chart.grouping} onChange={(grouping) => onChange({ grouping })} options={stackings(chart.kind)} />}
              {VARIANTS[chart.kind] && <Segmented value={chart.variant as string} onChange={(variant) => onChange({ variant })} options={VARIANTS[chart.kind]!} />}
              {chart.kind === 'surface' && <SelectField value={chart.variant} options={SURFACES} onChange={(variant) => onChange({ variant })} />}
              {type === 'stock' && chart.series.length === 4 && (
                <SelectField
                  label="First series"
                  value={chart.series[0].kind === 'stock' ? 'open' : 'volume'}
                  options={[
                    { value: 'open', label: 'Open' },
                    { value: 'volume', label: 'Volume' },
                  ]}
                  onChange={(v) => onChange({ volume: v === 'volume' })}
                />
              )}
              <Entry label="Title" name="Chart title" value={chart.title ?? ''} placeholder="No title" commit={(title) => onChange({ title })} />
              <div className="ed-pair end-wide">
                <Entry
                  label="Data"
                  name="Cells the chart plots"
                  title="The cells it plots. A first row and column of labels name the series and categories."
                  value={chart.range ?? ''}
                  placeholder="A1:C7"
                  commit={(range) => range && setRefused(onChange({ range }) ? null : type)}
                />
                <SelectField value={chart.legend ?? 'none'} options={LEGENDS} onChange={(v) => onChange({ legend: v })} />
              </div>
            </Section>
            {!tabbed && <AltTextSection alt={chart.alt} onChange={(alt) => onChange({ alt })} />}
          </>
        ),
        'alt-text': tabbed && <AltTextSection alt={chart.alt} onChange={(alt) => onChange({ alt })} />,
        'chart-axes': !pie && !['other', 'radar', 'surface'].includes(chart.kind) && (
          <Section title="Axis titles">
            {axisField('X axis', bar ? chart.valTitle : chart.catTitle, bar ? 'valTitle' : 'catTitle')}
            {axisField('Y axis', bar ? chart.catTitle : chart.valTitle, bar ? 'catTitle' : 'valTitle')}
            {chart.series.some((s) => s.second) && axisField('Second axis', chart.secondTitle, 'secondTitle')}
          </Section>
        ),
        // A surface's colors are its values', not its series'.
        'chart-series': !pie && series && chart.kind !== 'surface' && (
          <>
            <Section title="Series">
              {chart.series.map((s, i) => (
                <div key={i} className="chart-series-row">
                  <span title={s.name}>{s.name}</span>
                  <ColorField value={colorOf(i)} onChange={(hex) => onChange({ color: [i, hex] })} />
                </div>
              ))}
              {several && (fits || barred || combines(series.kind)) && (
                <SelectField label="Series" value={String(index)} options={chart.series.map((s, i) => ({ value: String(i), label: s.name || `Series ${i + 1}` }))} onChange={(v) => setSelected(Number(v))} />
              )}
              {several && chart.series.every((s) => combines(s.kind)) && <SelectField label="Type" value={series.kind} options={SERIES_KINDS} onChange={(kind) => change({ kind })} />}
              {type === 'combo' && stacks(series.kind) && <Segmented value={series.grouping} onChange={(grouping) => change({ grouping })} options={stackings(series.kind)} />}
              {several && type !== 'stock' && (stacks(series.kind) || series.kind === 'scatter') && (
                <BlockRow end={<Switch label="Second axis" checked={series.second} onChange={(second) => change({ second })} />}>Second axis</BlockRow>
              )}
            </Section>
            {fits && (
              <Section
                title="Trendlines"
                actions={
                  <>
                    {of}
                    <IconButton label="Add trendline" size="sm" onClick={() => setTrends([...trends, { kind: 'linear', equation: false, rSquared: false }])}>
                      <Plus size={14} />
                    </IconButton>
                  </>
                }
              >
                {trends.length > 0 && trends.map((t, i) => {
                  const set = (patch: Partial<Trendline>) => setTrends(trends.map((o, k) => (k === i ? { ...o, ...patch } : o)))
                  const number = (text: string) => (text !== '' && Number.isFinite(Number(text)) ? Number(text) : undefined)
                  const n = trends.length > 1 ? ` ${i + 1}` : ''
                  return (
                    <div key={i} className="chart-fit" role="group" aria-label={`Trendline${n}`}>
                      <div className="chart-fit-head">
                        <SelectField value={t.kind} options={TRENDS} onChange={(kind) => set({ kind: kind as Trendline['kind'], order: undefined })} />
                        <IconButton label={`Delete trendline${n}`} size="sm" onClick={() => setTrends(trends.filter((_, k) => k !== i))}>
                          <Trash2 size={14} />
                        </IconButton>
                      </div>
                      {!t.points.length && <p className="ed-empty">These values can’t have that trendline.</p>}
                      <ColorField value={t.look.ink ?? colorOf(index)} onChange={(color) => set({ color })} />
                      <Entry label="Name" value={t.name ?? ''} placeholder={t.called} commit={(name) => set({ name })} />
                      {t.kind === 'polynomial' && <NumberField label="Order" value={t.order ?? 2} min={2} max={6} onCommit={(order) => set({ order })} />}
                      {t.kind === 'movingAverage' && <NumberField label="Points" value={t.order ?? 2} min={2} max={255} onCommit={(order) => set({ order })} />}
                      {t.kind !== 'movingAverage' && (
                        <>
                          <div className="ed-pair">
                            <NumberField label="Forward" value={t.forward ?? 0} min={0} precision={3} onCommit={(forward) => set({ forward })} />
                            <NumberField label="Back" value={t.backward ?? 0} min={0} precision={3} onCommit={(backward) => set({ backward })} />
                          </div>
                          {!['logarithmic', 'power'].includes(t.kind) && <Entry label="Intercept" value={t.intercept === undefined ? '' : String(t.intercept)} placeholder="Automatic" commit={(v) => set({ intercept: number(v) })} />}
                          <Checkbox label="Equation" checked={t.equation} onChange={(equation) => set({ equation })} />
                          <Checkbox label="R²" checked={t.rSquared} onChange={(rSquared) => set({ rSquared })} />
                        </>
                      )}
                    </div>
                  )
                })}
              </Section>
            )}
            {barred && (
              <Section
                title="Error bars"
                actions={
                  <>
                    {of}
                    <IconButton label="Add error bars" size="sm" disabled={!free.length} onClick={() => setErrors([...errors, { x: free[0], amount: 'standardError', value: 1, sides: 'both', caps: true }])}>
                      <Plus size={14} />
                    </IconButton>
                  </>
                }
              >
                {errors.length > 0 && errors.map((e, i) => {
                  const set = (patch: Partial<ErrorBars>) => setErrors(errors.map((o, k) => (k === i ? { ...o, ...patch } : o)))
                  const way = ways.length > 1 ? (e.x ? 'X ' : 'Y ') : ''
                  return (
                    <div key={i} className="chart-fit" role="group" aria-label={`${way}Error bars`.trim()}>
                      <div className="chart-fit-head">
                        <SelectField label={way || undefined} value={e.amount} options={AMOUNTS} onChange={(amount) => set({ amount: amount as ErrorBars['amount'], value: { fixed: 1, percent: 5, deviation: 1 }[amount] ?? 0 })} />
                        <IconButton label={`Delete ${way}error bars`} size="sm" onClick={() => setErrors(errors.filter((_, k) => k !== i))}>
                          <Trash2 size={14} />
                        </IconButton>
                      </div>
                      <ColorField value={e.look.ink ?? '#404040'} onChange={(color) => set({ color })} />
                      {['fixed', 'percent', 'deviation'].includes(e.amount) && <NumberField label="Amount" value={e.value} min={0} precision={4} suffix={e.amount === 'percent' ? '%' : undefined} onCommit={(value) => set({ value })} />}
                      {e.amount === 'custom' && (
                        <div className="ed-pair">
                          <Entry label="Plus" value={e.plus ?? ''} placeholder="A1:A5" name="Cells with the plus amounts" commit={(plus) => set({ plus })} />
                          <Entry label="Minus" value={e.minus ?? ''} placeholder="A1:A5" name="Cells with the minus amounts" commit={(minus) => set({ minus })} />
                        </div>
                      )}
                      <SelectField label="Direction" value={e.sides} options={SIDES} onChange={(sides) => set({ sides: sides as ErrorBars['sides'] })} />
                      <Checkbox label="End caps" checked={e.caps} onChange={(caps) => set({ caps })} />
                    </div>
                  )
                })}
              </Section>
            )}
          </>
        ),
      }}
    />
  )
}
