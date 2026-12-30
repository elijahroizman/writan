import { Baseline, Bold, Funnel, PaintBucket, Pencil, Plus, Sheet, Table2, Trash2 } from 'lucide-react'
import { memo, useEffect, useState } from 'react'
import type React from 'react'
import { AltTextSection } from '../AltText'
import { Act, ActGrid, ColorButton, Tools } from '../blocks'
import { Button, Checkbox, ColorField, IconButton, Section, Segmented, SelectField, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { Icons, RuleSpec, RuleView, SheetsEngine, TablePatch, TableView, ValidationSpec } from '../../engine/sheets/engine'
import { columnName } from '../../engine/sheets/engine'
import { StylePicker } from './StylePicker'

export type Run = (cmd: Record<string, unknown> & { cmd: string }) => unknown

/** What a refused command says, if it was refused. */
export function refusal(out: unknown): string | null {
  return out && typeof out === 'object' && 'error' in out ? String((out as { error: unknown }).error) : null
}

/** Typing in an inspector field stays in it: Enter commits, and the grid doesn't see the keys. */
export function keepKeys(e: React.KeyboardEvent<HTMLInputElement>, commit?: () => void) {
  e.stopPropagation()
  if (e.key === 'Enter') {
    if (commit) commit()
    else e.currentTarget.blur()
  }
}

function a1(r: { r0: number; c0: number; r1: number; c1: number }) {
  const start = `${columnName(r.c0)}${r.r0 + 1}`
  return r.r0 === r.r1 && r.c0 === r.c1 ? start : `${start}:${columnName(r.c1)}${r.r1 + 1}`
}

/** `A1:B5 D2` as ranges, rows and columns from 0. */
function rangesOf(text: string) {
  const out: { r0: number; c0: number; r1: number; c1: number }[] = []
  for (const part of text.split(/[\s,;]+/)) {
    const m = /^\$?([A-Z]+)\$?(\d+)(?::\$?([A-Z]+)\$?(\d+))?$/i.exec(part)
    if (!m) continue
    const col = (s: string) => [...s.toUpperCase()].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0) - 1
    const [c0, r0] = [col(m[1]), Number(m[2]) - 1]
    const [c1, r1] = m[3] ? [col(m[3]), Number(m[4]) - 1] : [c0, r0]
    out.push({ r0: Math.min(r0, r1), c0: Math.min(c0, c1), r1: Math.max(r0, r1), c1: Math.max(c0, c1) })
  }
  return out
}

/* ───────────── Tables ───────────── */

const TABLE_PARTS = [
  ['header', 'Header row'],
  ['total', 'Total row'],
  ['rowBands', 'Row bands'],
  ['columnBands', 'Column bands'],
  ['firstColumn', 'First column'],
  ['lastColumn', 'Last column'],
] as const

export const TableSection = memo(function TableSection({ engine, onRun, onPivot, onSlicers }: { engine: SheetsEngine; onRun: Run; onPivot: () => void; onSlicers: () => void }) {
  const { table, sheet } = useEngineSelector(
    engine,
    (e) => ({ table: e.cell?.table ?? null, sheet: e.state.sheet }),
    { table: null as TableView | null, sheet: 0 },
  )
  const [note, setNote] = useState<string | null>(null)
  const change = (patch: TablePatch) => {
    if (!table) return
    void engine.loadCommands().then(
      () => setNote(engine.disposed ? null : engine.changeTable(sheet, table.name, patch)),
      () => setNote('Check your internet connection and try again.'),
    )
  }
  const rename = (input: HTMLInputElement) => {
    const to = input.value.trim()
    if (!table || !to || to === table.name) {
      input.value = table?.name ?? ''
      return setNote(null)
    }
    const name = table.name
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const why = refusal(onRun({ cmd: 'renameTable', name, to }))
        setNote(why)
        if (why) input.value = name
      },
      () => {
        setNote('Check your internet connection and try again.')
        input.value = name
      },
    )
  }
  return (
    <>
      <Section title="Table" actions={table && <span className="block-count">{table.range}</span>}>
        {table ? (
          <TextField
            key={table.name}
            label="Name"
            defaultValue={table.name}
            aria-label="Table name"
            spellCheck={false}
            onKeyDown={(e) => keepKeys(e)}
            onBlur={(e) => rename(e.currentTarget)}
          />
        ) : null}
        {table && (
          <>
            <StylePicker key={`${table.name} style`} label="Table style" value={table.style ?? ''} read={() => engine.tableStyles()} onPick={(style) => change({ style })} />
            <div className="grid-2">
              {TABLE_PARTS.map(([part, label]) => (
                <Checkbox key={part} label={label} checked={table[part]} onChange={(on) => change({ [part]: on })} />
              ))}
            </div>
          </>
        )}
        <ActGrid columns={1}>
          {!table && (
            <Act
              icon={<Table2 size={15} />}
              label="Make table"
              title="Use the first row as headers"
              onClick={() => {
                const targetSheet = sheet
                const targetRange = engine.range
                const editRevision = engine.editRevision
                engine.afterCommands(
                  () => {
                    if (engine.editRevision !== editRevision) return
                    setNote(refusal(onRun({ cmd: 'createTable', sheet: targetSheet, range: targetRange })))
                  },
                  () => setNote('Check your internet connection and try again.'),
                )
              }}
            />
          )}
          {table && <Act icon={<Funnel size={15} />} label="Insert slicers…" title="Filter the table with buttons" onClick={onSlicers} />}
          <Act icon={<Sheet size={15} />} label="Make PivotTable…" title="Summarize data by category" onClick={onPivot} />
        </ActGrid>
        {note && <p className="ed-empty">{note}</p>}
      </Section>
      {table && (
        <AltTextSection
          key={table.range}
          alt={table.alt}
          open={false}
          decorates={false}
          onChange={(alt) => {
            const name = table.name
            const editRevision = engine.editRevision
            engine.afterCommands(() => {
              if (engine.editRevision === editRevision) onRun({ cmd: 'tableAltText', name, alt })
            })
          }}
        />
      )}
    </>
  )
})

/* ───────────── Conditional formatting ───────────── */

/** The rules the inspector offers, each a `cfRule` type with what tells it apart. */
const CHOICES: { value: string; label: string; spec: Partial<RuleSpec> }[] = [
  { value: 'greaterThan', label: 'Greater than', spec: { kind: 'cellIs', operator: 'greaterThan' } },
  { value: 'lessThan', label: 'Less than', spec: { kind: 'cellIs', operator: 'lessThan' } },
  { value: 'between', label: 'Between', spec: { kind: 'cellIs', operator: 'between' } },
  { value: 'equal', label: 'Equal to', spec: { kind: 'cellIs', operator: 'equal' } },
  { value: 'notEqual', label: 'Not equal to', spec: { kind: 'cellIs', operator: 'notEqual' } },
  { value: 'greaterThanOrEqual', label: 'At least', spec: { kind: 'cellIs', operator: 'greaterThanOrEqual' } },
  { value: 'lessThanOrEqual', label: 'At most', spec: { kind: 'cellIs', operator: 'lessThanOrEqual' } },
  { value: 'notBetween', label: 'Not between', spec: { kind: 'cellIs', operator: 'notBetween' } },
  { value: 'containsText', label: 'Text contains', spec: { kind: 'containsText' } },
  { value: 'notContainsText', label: 'Text doesn’t contain', spec: { kind: 'notContainsText' } },
  { value: 'beginsWith', label: 'Text begins with', spec: { kind: 'beginsWith' } },
  { value: 'endsWith', label: 'Text ends with', spec: { kind: 'endsWith' } },
  { value: 'containsBlanks', label: 'Blank', spec: { kind: 'containsBlanks' } },
  { value: 'notContainsBlanks', label: 'Not blank', spec: { kind: 'notContainsBlanks' } },
  { value: 'duplicateValues', label: 'Duplicates', spec: { kind: 'duplicateValues' } },
  { value: 'uniqueValues', label: 'Unique values', spec: { kind: 'uniqueValues' } },
  { value: 'top', label: 'Top', spec: { kind: 'top10', bottom: false } },
  { value: 'bottom', label: 'Bottom', spec: { kind: 'top10', bottom: true } },
  { value: 'above', label: 'Above average', spec: { kind: 'aboveAverage', below: false } },
  { value: 'below', label: 'Below average', spec: { kind: 'aboveAverage', below: true } },
  { value: 'expression', label: 'Formula', spec: { kind: 'expression' } },
  { value: 'colorScale', label: 'Color scale', spec: { kind: 'colorScale' } },
  { value: 'dataBar', label: 'Data bar', spec: { kind: 'dataBar' } },
  { value: 'iconSet', label: 'Icons', spec: { kind: 'iconSet' } },
]

/** Excel's sets of icons, by its names. Those with `newer` are only in rules Excel 2010 and later wrote. */
const ICON_SETS: { value: string; label: string; newer?: boolean }[] = [
  { value: '3Arrows', label: '3 arrows' },
  { value: '3ArrowsGray', label: '3 arrows, gray' },
  { value: '3Triangles', label: '3 triangles', newer: true },
  { value: '4Arrows', label: '4 arrows' },
  { value: '4ArrowsGray', label: '4 arrows, gray' },
  { value: '5Arrows', label: '5 arrows' },
  { value: '5ArrowsGray', label: '5 arrows, gray' },
  { value: '3TrafficLights1', label: '3 traffic lights' },
  { value: '3TrafficLights2', label: '3 traffic lights, framed' },
  { value: '3Signs', label: '3 signs' },
  { value: '4TrafficLights', label: '4 traffic lights' },
  { value: '4RedToBlack', label: '4 circles, red to black' },
  { value: '3Symbols', label: '3 symbols, in circles' },
  { value: '3Symbols2', label: '3 symbols' },
  { value: '3Flags', label: '3 flags' },
  { value: '3Stars', label: '3 stars', newer: true },
  { value: '4Rating', label: '4 bars' },
  { value: '5Rating', label: '5 bars' },
  { value: '5Quarters', label: '5 quarters' },
  { value: '5Boxes', label: '5 boxes', newer: true },
]

/** A set as Excel starts it: each icon for an equal share of the values. */
const iconsIn = (set: string, was?: Icons | null): Icons => {
  const n = Number(set[0])
  const from = was?.from.length === n - 1 ? was.from : Array.from({ length: n - 1 }, (_, i) => ({ kind: 'percent', value: String(Math.round(((i + 1) * 100) / n)), over: false }))
  return { reverse: false, only: false, ...was, set, from }
}

function choiceOf(r: RuleSpec) {
  if (r.kind === 'cellIs') return r.operator
  if (r.kind === 'top10') return r.bottom ? 'bottom' : 'top'
  if (r.kind === 'aboveAverage') return r.below ? 'below' : 'above'
  return r.kind
}

/** A rule in a few words: `Greater than 4`, `Top 10%`, `Color scale`. */
function describe(r: RuleSpec) {
  const choice = CHOICES.find((c) => c.value === choiceOf(r))
  if (!choice) return r.kind.replace(/([A-Z])/g, ' $1').replace(/^./, (c) => c.toUpperCase()).trim()
  if (r.kind === 'cellIs') return r.operator.endsWith('etween') ? `${choice.label} ${r.value1} and ${r.value2}` : `${choice.label} ${r.value1}`
  if (['containsText', 'notContainsText', 'beginsWith', 'endsWith'].includes(r.kind)) return `${choice.label} “${r.text}”`
  if (r.kind === 'top10') return `${choice.label} ${r.rank}${r.percent ? '%' : ''}`
  if (r.kind === 'expression') return r.value1
  if (r.icons) return ICON_SETS.find((s) => s.value === r.icons!.set)?.label ?? choice.label
  return choice.label
}

const LIGHT_RED: Pick<RuleSpec, 'fill' | 'color'> = { fill: 'FFC7CE', color: '9C0006' }

function newRule(range: string): RuleSpec {
  return { range, kind: 'cellIs', operator: 'greaterThan', value1: '', value2: '', text: '', rank: 10, percent: false, bottom: false, below: false, ...LIGHT_RED, bold: false, colors: [], icons: null }
}

export const ConditionalSection = memo(function ConditionalSection({ engine, onRun }: { engine: SheetsEngine; onRun: Run }) {
  const sheet = useEngineSelector(engine, (e) => e.state.sheet, 0)
  return (
    <Section title="Conditional formatting" collapsible defaultOpen={false}>
      {/* A rule being edited belongs to its sheet, so another sheet starts afresh. */}
      <ConditionalRules key={sheet} engine={engine} onRun={onRun} />
    </Section>
  )
})

/** The rules on the selected cells, mounted only while the block is open. */
export function ConditionalRules({ engine, onRun }: { engine: SheetsEngine; onRun: Run }) {
  const [, setLoaded] = useState(engine.commandsHere)
  useEffect(() => {
    if (engine.commandsHere) return
    let live = true
    void engine.loadCommands().then(() => {
      if (live && !engine.disposed) setLoaded(true)
    }, () => {})
    return () => {
      live = false
    }
  }, [engine])
  const { sheet, selection, rules } = useEngineSelector(
    engine,
    (e) => {
      const sel = e.range
      const rules = e.rulesOf(e.state.sheet).filter((r) => rangesOf(r.range).some((g) => g.r0 <= sel.r1 && sel.r0 <= g.r1 && g.c0 <= sel.c1 && sel.c0 <= g.c1))
      return { sheet: e.state.sheet, selection: a1(sel), rules }
    },
    { sheet: 0, selection: 'A1', rules: [] as RuleView[] },
  )
  // The rule being edited, as it was when its form opened (`null` for a new one).
  const [draft, setDraft] = useState<{ id: string | null; original: RuleView | null; spec: RuleSpec } | null>(null)
  const [note, setNote] = useState<string | null>(null)
  const del = (id: string) => {
    const targetSheet = sheet
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        setNote(refusal(onRun({ cmd: 'deleteConditional', sheet: targetSheet, id })))
        setDraft(null)
      },
      () => setNote('Check your internet connection and try again.'),
    )
  }
  return (
    <>
      {rules.length === 0 && !draft && <p className="ed-empty">No rules on these cells</p>}
      {rules.map((r) => (
        <div key={r.id} className={`cf-rule ${draft?.id === r.id ? 'on' : ''}`}>
          <span className="cf-swatch" style={swatch(r)} aria-hidden />
          <span className="cf-text" title={`${describe(r)} · ${r.range}`}>
            {describe(r)}
            <span className="cf-range">{r.range}</span>
          </span>
          {r.editable && (
            <IconButton label="Edit rule" size="sm" onClick={() => { setNote(null); setDraft({ id: r.id, original: r, spec: { ...r } }) }}>
              <Pencil size={13} />
            </IconButton>
          )}
          <IconButton label="Delete rule" size="sm" onClick={() => del(r.id)}>
            <Trash2 size={13} />
          </IconButton>
        </div>
      ))}
      {draft ? (
        <RuleForm
          key={draft.id ?? 'new'}
          spec={draft.spec}
          isNew={draft.id === null}
          onCancel={() => { setDraft(null); setNote(null) }}
          onSave={(spec) => {
            // A rule is found by its place in the sheet. If someone else changed the rules since,
            // that place can hold another one.
            const now = draft.id === null ? null : engine.rulesOf(sheet).find((r) => r.id === draft.id)
            if (draft.original && JSON.stringify(now) !== JSON.stringify(draft.original)) {
              setDraft(null)
              return setNote('That rule changed meanwhile. Open it again to edit it.')
            }
            const targetSheet = sheet
            const draftId = draft.id
            const editRevision = engine.editRevision
            engine.afterCommands(
              () => {
                if (engine.editRevision !== editRevision) return
                const why = refusal(onRun({ cmd: 'setConditional', sheet: targetSheet, id: draftId, rule: spec }))
                setNote(why)
                if (!why) setDraft(null)
              },
              () => setNote('Check your internet connection and try again.'),
            )
          }}
        />
      ) : (
        <ActGrid columns={1}>
          <Act icon={<Plus size={15} />} label="Add rule" onClick={() => { setNote(null); setDraft({ id: null, original: null, spec: newRule(selection) }) }} />
        </ActGrid>
      )}
      {note && <p className="ed-empty">{note}</p>}
    </>
  )
}

function swatch(r: RuleSpec): React.CSSProperties {
  if (r.kind === 'colorScale' && r.colors.length) return { background: `linear-gradient(90deg, ${r.colors.map((c) => `#${c}`).join(', ')})` }
  if (r.kind === 'dataBar' && r.colors[0]) return { background: `linear-gradient(90deg, #${r.colors[0]} 60%, transparent 60%)` }
  return { background: r.fill ? `#${r.fill}` : 'transparent', color: r.color ? `#${r.color}` : undefined, fontWeight: r.bold ? 700 : undefined }
}

function RuleForm({ spec: initial, isNew, onSave, onCancel }: { spec: RuleSpec; isNew: boolean; onSave: (spec: RuleSpec) => void; onCancel: () => void }) {
  const [spec, setSpec] = useState(initial)
  const set = (patch: Partial<RuleSpec>) => setSpec((s) => ({ ...s, ...patch }))
  const choice = choiceOf(spec)
  const pick = (value: string) => {
    const c = CHOICES.find((x) => x.value === value)
    if (!c) return
    const colors = c.spec.kind === 'colorScale' ? (spec.colors.length >= 2 ? spec.colors : ['F8696B', 'FFEB84', '63BE7B']) : c.spec.kind === 'dataBar' ? [spec.colors[0] ?? '638EC6'] : []
    // A format rule picked after a scale or bar starts with Excel's light red; Top starts at 10.
    const format = !['colorScale', 'dataBar', 'iconSet'].includes(c.spec.kind ?? '') && !spec.fill && !spec.color && !spec.bold ? LIGHT_RED : {}
    set({ ...c.spec, colors, ...format, rank: spec.rank || 10, icons: c.spec.kind === 'iconSet' ? (spec.icons ?? iconsIn('3TrafficLights1')) : null })
  }
  const text = (label: string, key: 'value1' | 'value2' | 'text' | 'range', placeholder?: string) => (
    <TextField
      label={label}
      value={spec[key]}
      placeholder={placeholder}
      spellCheck={false}
      onChange={(e) => set({ [key]: e.currentTarget.value })}
      onKeyDown={(e) => keepKeys(e, () => onSave(spec))}
    />
  )
  const scale = spec.kind === 'colorScale' || spec.kind === 'dataBar' || spec.kind === 'iconSet'
  const { icons } = spec
  const newer = ICON_SETS.some((s) => s.newer && s.value === initial.icons?.set)
  return (
    <div className="cf-form">
      <SelectField value={choice} options={CHOICES.map(({ value, label }) => ({ value, label }))} onChange={pick} />
      {spec.kind === 'cellIs' &&
        (spec.operator.endsWith('etween') ? (
          <div className="ed-pair">
            {text('From', 'value1', '1')}
            {text('To', 'value2', '10')}
          </div>
        ) : (
          text('Value', 'value1', '10, Done or =B1')
        ))}
      {['containsText', 'notContainsText', 'beginsWith', 'endsWith'].includes(spec.kind) && text('Text', 'text')}
      {spec.kind === 'expression' && text('Formula', 'value1', '=$B2>100')}
      {spec.kind === 'top10' && (
        <div className="ed-pair">
          <TextField
            label="How many"
            inputMode="numeric"
            value={String(spec.rank || '')}
            onChange={(e) => set({ rank: Math.max(0, Math.floor(Number(e.currentTarget.value) || 0)) })}
            onKeyDown={(e) => keepKeys(e, () => onSave(spec))}
          />
          <Segmented value={spec.percent ? 'percent' : 'items'} onChange={(v) => set({ percent: v === 'percent' })} options={[{ value: 'items', label: 'Cells' }, { value: 'percent', label: '%' }]} />
        </div>
      )}
      {spec.kind === 'colorScale' && (
        <>
          <Segmented
            value={spec.colors.length === 3 ? '3' : '2'}
            onChange={(n) => set({ colors: n === '3' ? [spec.colors[0], 'FFEB84', spec.colors[spec.colors.length - 1]] : [spec.colors[0], spec.colors[spec.colors.length - 1]] })}
            options={[{ value: '2', label: 'Two colors' }, { value: '3', label: 'Three colors' }]}
          />
          {spec.colors.map((c, i) => (
            <ColorField key={i} label={i === 0 ? 'Lowest' : i === spec.colors.length - 1 ? 'Highest' : 'Middle'} value={c} onChange={(hex) => set({ colors: spec.colors.map((x, j) => (j === i ? hex : x)) })} />
          ))}
        </>
      )}
      {spec.kind === 'dataBar' && <ColorField label="Bar" value={spec.colors[0] ?? '638EC6'} onChange={(hex) => set({ colors: [hex] })} />}
      {icons && (
        <>
          <SelectField value={icons.set} options={ICON_SETS.filter((s) => newer || !s.newer)} onChange={(to) => set({ icons: iconsIn(to, icons) })} />
          {icons.from.map((f, i) => {
            const put = (patch: Partial<typeof f>) => set({ icons: { ...icons, from: icons.from.map((x, j) => (j === i ? { ...x, ...patch } : x)) } })
            return (
              <div className="ed-pair" key={i}>
                <TextField label={`Icon ${i + 2} ${f.over ? 'over' : 'from'}`} value={f.value} spellCheck={false} onChange={(e) => put({ value: e.currentTarget.value })} onKeyDown={(e) => keepKeys(e, () => onSave(spec))} />
                <SelectField value={f.kind} options={[{ value: 'percent', label: 'Percent' }, { value: 'num', label: 'Number' }, { value: 'percentile', label: 'Percentile' }, { value: 'formula', label: 'Formula' }]} onChange={(kind) => put({ kind })} />
              </div>
            )
          })}
          <Checkbox label="Reverse the icons" checked={icons.reverse} onChange={(reverse) => set({ icons: { ...icons, reverse } })} />
          <Checkbox label="Hide the values" checked={icons.only} onChange={(only) => set({ icons: { ...icons, only } })} />
        </>
      )}
      {!scale && (
        <Tools label="Format">
          <ColorButton value={spec.fill} label="Fill" icon={<PaintBucket size={15} />} onChange={(hex) => set({ fill: hex })} />
          <ColorButton value={spec.color} label="Text color" icon={<Baseline size={15} />} onChange={(hex) => set({ color: hex })} />
          <IconButton label="Bold" active={spec.bold} onClick={() => set({ bold: !spec.bold })}>
            <Bold size={15} />
          </IconButton>
        </Tools>
      )}
      {text('Applies to', 'range', 'A1:A10')}
      <div className="ed-pair">
        <Button onClick={onCancel}>Cancel</Button>
        <Button variant="primary" onClick={() => onSave(spec)}>
          {isNew ? 'Add' : 'Save'}
        </Button>
      </div>
    </div>
  )
}

/* ───────────── Data validation ───────────── */

const ALLOW = [
  { value: 'any', label: 'Any value' },
  { value: 'list', label: 'List' },
  { value: 'whole', label: 'Whole number' },
  { value: 'decimal', label: 'Decimal' },
  { value: 'date', label: 'Date' },
  { value: 'textLength', label: 'Text length' },
  { value: 'custom', label: 'Formula' },
]

const OPERATORS = [
  { value: 'between', label: 'Between' },
  { value: 'notBetween', label: 'Not between' },
  { value: 'equal', label: 'Equal to' },
  { value: 'notEqual', label: 'Not equal to' },
  { value: 'greaterThan', label: 'Greater than' },
  { value: 'lessThan', label: 'Less than' },
  { value: 'greaterThanOrEqual', label: 'At least' },
  { value: 'lessThanOrEqual', label: 'At most' },
]

const NO_RULE: ValidationSpec = {
  range: '',
  kind: 'any',
  operator: 'between',
  value1: '',
  value2: '',
  allowBlank: true,
  dropdown: true,
  promptTitle: '',
  prompt: '',
  showError: true,
  errorStyle: 'stop',
  errorTitle: '',
  error: '',
}

export const ValidationSection = memo(function ValidationSection({ engine, onRun }: { engine: SheetsEngine; onRun: Run }) {
  return (
    <Section title="Data validation" collapsible defaultOpen={false}>
      <ValidationRule engine={engine} onRun={onRun} />
    </Section>
  )
})

/** The selected cells' validation, mounted only while the block is open. */
export function ValidationRule({ engine, onRun }: { engine: SheetsEngine; onRun: Run }) {
  const { rule, selection, sheet } = useEngineSelector(
    engine,
    (e) => ({ rule: e.cell?.validationRule ?? null, selection: a1(e.range), sheet: e.state.sheet }),
    { rule: null as ValidationSpec | null, selection: 'A1', sheet: 0 },
  )
  // A new form for each selection and each saved change.
  return <ValidationForm key={`${sheet}|${selection}|${JSON.stringify(rule)}`} engine={engine} rule={rule} onRun={onRun} />
}

function ValidationForm({ engine, rule, onRun }: { engine: SheetsEngine; rule: ValidationSpec | null; onRun: Run }) {
  const [spec, setSpec] = useState<ValidationSpec>(rule ?? NO_RULE)
  const [note, setNote] = useState<string | null>(null)
  const set = (patch: Partial<ValidationSpec>) => setSpec((s) => ({ ...s, ...patch }))
  const apply = () => {
    const targetSheet = engine.state.sheet
    const targetRange = engine.range
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        setNote(refusal(onRun({ cmd: 'setValidation', sheet: targetSheet, range: targetRange, rule: spec })))
      },
      () => setNote('Check your internet connection and try again.'),
    )
  }
  const field = (label: string, key: 'value1' | 'value2' | 'prompt' | 'error', placeholder?: string) => (
    <TextField
      label={label}
      value={spec[key]}
      placeholder={placeholder}
      spellCheck={key === 'prompt' || key === 'error'}
      // Typing an error message means the alert should show.
      onChange={(e) => set({ [key]: e.currentTarget.value, ...(key === 'error' && { showError: true }) })}
      onKeyDown={(e) => keepKeys(e, apply)}
    />
  )
  const numeric = ['whole', 'decimal', 'date', 'textLength'].includes(spec.kind)
  const example = spec.kind === 'date' ? ['2026-01-01', '2026-12-31'] : ['1', '10']
  return (
    <div className="cf-form">
      <SelectField value={spec.kind} options={ALLOW} onChange={(kind) => set({ kind, ...(spec.kind === 'any' && { showError: true }) })} />
      {spec.kind === 'list' && (
        <>
          {field('Choices', 'value1', 'Yes, No or =$A$1:$A$5')}
          <Checkbox checked={spec.dropdown} onChange={(dropdown) => set({ dropdown })} label="Show the list’s arrow" />
        </>
      )}
      {numeric && (
        <>
          <SelectField value={spec.operator || 'between'} options={OPERATORS} onChange={(operator) => set({ operator })} />
          {spec.operator === 'between' || spec.operator === 'notBetween' || !spec.operator ? (
            <div className="ed-pair">
              {field('From', 'value1', example[0])}
              {field('To', 'value2', example[1])}
            </div>
          ) : (
            field('Value', 'value1', example[0])
          )}
        </>
      )}
      {spec.kind === 'custom' && field('Formula', 'value1', '=LEN(A1)<=10')}
      {spec.kind !== 'any' && <Checkbox checked={spec.allowBlank} onChange={(allowBlank) => set({ allowBlank })} label="Allow blank cells" />}
      {field('Message', 'prompt', 'Shown when a cell is selected')}
      {spec.kind !== 'any' && (
        <>
          <Segmented
            value={spec.errorStyle || 'stop'}
            onChange={(errorStyle) => set({ errorStyle, showError: true })}
            options={[
              { value: 'stop', label: 'Refuse' },
              { value: 'warning', label: 'Warn' },
              { value: 'information', label: 'Inform' },
            ]}
          />
          {field('Error', 'error', 'Shown when a value doesn’t fit')}
        </>
      )}
      <div className="ed-pair">
        <Button
          disabled={!rule}
          onClick={() => {
            const targetSheet = engine.state.sheet
            const targetRange = engine.range
            const editRevision = engine.editRevision
            engine.afterCommands(
              () => {
                if (engine.editRevision !== editRevision) return
                setNote(refusal(onRun({ cmd: 'clearValidation', sheet: targetSheet, range: targetRange })))
              },
              () => setNote('Check your internet connection and try again.'),
            )
          }}
        >
          Remove
        </Button>
        <Button variant="primary" onClick={apply}>
          Apply
        </Button>
      </div>
      {note && <p className="ed-empty">{note}</p>}
    </div>
  )
}
