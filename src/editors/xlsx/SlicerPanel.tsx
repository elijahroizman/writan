// The inspector for the selected slicer or timeline: what it's called, what it filters and how it looks.

import { ChevronDown, FunnelX, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { Act, ActGrid } from '../blocks'
import { Button, Checkbox, NumberField, Section, Segmented, SelectField, TextField } from '../../components/ui'
import type { SheetsEngine } from '../../engine/sheets/engine'
import type { SliceOp, SlicerPatch, SlicerStyle, SlicerView } from '../../engine/sheets/slicer'

const LEVELS = [
  { value: '0', label: 'Years' },
  { value: '1', label: 'Quarters' },
  { value: '2', label: 'Months' },
  { value: '3', label: 'Days' },
]

export default function SlicerPanel({ engine, view, onChange }: { engine: SheetsEngine; view: SlicerView; onChange: (op: SliceOp) => void }) {
  const [styles, setStyles] = useState<SlicerStyle[] | null>(null)
  const set = (patch: SlicerPatch) => onChange({ do: 'set', patch })
  const s = view.slicer
  const line = view.line
  const kind = view.timeline ? 'Timeline' : 'Slicer'
  const shown = view.style.replace(/^(Time)?SlicerStyle/, '').replace(/(\d+)$/, ' $1') || 'Automatic'
  return (
    <>
      <Section title={kind} actions={<span className="block-count">{view.table ?? view.field}</span>}>
        {view.locked && <p className="ed-empty">{view.locked}</p>}
        <TextField
          key={view.caption}
          label="Caption"
          defaultValue={view.caption}
          onKeyDown={(e) => {
            e.stopPropagation()
            if (e.key === 'Escape') e.currentTarget.value = view.caption
            if (e.key === 'Enter' || e.key === 'Escape') e.currentTarget.blur()
          }}
          onBlur={(e) => e.currentTarget.value !== view.caption && set({ caption: e.currentTarget.value })}
        />
        <ActGrid fit>
          <Act icon={<FunnelX size={15} />} label="Clear filter" disabled={!view.filtered || !!view.locked} onClick={() => onChange(view.timeline ? { do: 'range', from: null, to: null } : { do: 'pick', keys: null })} />
          <Act icon={<Trash2 size={15} />} label="Delete" title={`Delete the ${kind.toLowerCase()}. What it filtered stays filtered.`} onClick={() => onChange({ do: 'remove' })} />
        </ActGrid>
      </Section>
      {view.pivots.length > 1 && (
        <Section title="Filters">
          {view.pivots.map((p) => (
            <Checkbox key={`${p.sheet}:${p.name}`} label={`${p.name}, ${engine.sheets[p.sheet]?.name ?? ''}`} checked={p.on} onChange={(on) => onChange({ do: 'connect', sheet: p.sheet, pivot: p.name, on })} />
          ))}
        </Section>
      )}
      <Section title="Design">
        {line && <Segmented value={String(line.level)} options={LEVELS} onChange={(level) => set({ level: Number(level) })} />}
        <Button block aria-expanded={!!styles} aria-label={`Style: ${shown}`} onClick={() => setStyles(styles ? null : engine.slicerStyles(view.timeline))}>
          <span className="btn-label">{shown}</span>
          <ChevronDown size={14} />
        </Button>
        {styles && (
          <div className="table-looks ed-table-looks" role="group" aria-label={`${kind} styles`}>
            {styles.map((one) => (
              <button key={one.name} type="button" title={one.name} aria-label={one.name} aria-pressed={one.name === view.style} className={`table-look ${one.name === view.style ? 'on' : ''}`} onClick={() => set({ style: one.name === view.style ? '' : one.name })}>
                <span className="slicer-look" aria-hidden="true">
                  {[one.on, one.off, one.off].map(([fill, , edge], i) => (
                    <span key={i} style={{ background: fill ? `#${fill}` : undefined, borderColor: edge ? `#${edge}` : undefined }} />
                  ))}
                </span>
              </button>
            ))}
          </div>
        )}
        {s && (
          <>
            <SelectField label="Order" value={s.descending ? 'down' : 'up'} options={[{ value: 'up', label: 'Smallest first, or A to Z' }, { value: 'down', label: 'Largest first, or Z to A' }]} onChange={(v) => set({ descending: v === 'down' })} />
            <div className="grid-2">
              <NumberField label="Columns" value={s.columns} min={1} max={50} onCommit={(columns) => set({ columns })} />
              <NumberField label="Height" suffix="px" value={Math.round(s.rowHeight)} min={12} max={200} onCommit={(rowHeight) => set({ rowHeight })} />
            </div>
          </>
        )}
        <Checkbox label="Header" checked={view.header} onChange={(header) => set({ header })} />
        {s && (
          <>
            <Checkbox label="Items without data last" checked={s.dataFirst} onChange={(dataFirst) => set({ dataFirst })} />
            <Checkbox label="Hide items without data" checked={s.hideEmpty} onChange={(hideEmpty) => set({ hideEmpty })} />
          </>
        )}
        {line && (
          <>
            <Checkbox label="Selected dates" checked={line.label} onChange={(label) => set({ label })} />
            <Checkbox label="Time level" checked={line.levelLabel} onChange={(levelLabel) => set({ levelLabel })} />
            <Checkbox label="Scrollbar" checked={line.scrollbar} onChange={(scrollbar) => set({ scrollbar })} />
          </>
        )}
      </Section>
    </>
  )
}
