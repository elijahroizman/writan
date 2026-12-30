// A table’s controls for TabbedInspector.tsx.

import { memo, useState } from 'react'
import { Checkbox, Section, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { SheetsEngine, TablePatch, TableView } from '../../engine/sheets/engine'
import { AltTextSection } from '../AltText'
import { keepKeys, refusal, type Run } from './RulesPanel'
import { StylePicker } from './StylePicker'

const TABLE_ROWS = [
  ['header', 'Header row'],
  ['total', 'Total row'],
] as const

const TABLE_PARTS = [
  ['rowBands', 'Row bands'],
  ['columnBands', 'Column bands'],
  ['firstColumn', 'First column'],
  ['lastColumn', 'Last column'],
] as const

/** Changes the table the picked cell is in, and what to say when that can't be done. */
function useTable(engine: SheetsEngine) {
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
  return { table, note, setNote, change }
}

/** The style of the table the picked cell is in, and its first and last row. */
export const TableStyle = memo(function TableStyle({ engine }: { engine: SheetsEngine }) {
  const { table, note, change } = useTable(engine)
  if (!table) return null
  return (
    <>
      <StylePicker key={`${table.name} style`} label="Table style" value={table.style ?? ''} read={() => engine.tableStyles()} onPick={(style) => change({ style })} />
      <div className="grid-2">
        {TABLE_ROWS.map(([part, label]) => (
          <Checkbox key={part} label={label} checked={table[part]} onChange={(on) => change({ [part]: on })} />
        ))}
      </div>
      {note && <p className="ed-empty">{note}</p>}
    </>
  )
})

/** The rest of the table's settings: its name, and which more of its parts stand out. */
export const TableOptions = memo(function TableOptions({ engine, onRun }: { engine: SheetsEngine; onRun: Run }) {
  const { table, note, setNote, change } = useTable(engine)
  if (!table) return null
  const { name } = table
  const rename = (input: HTMLInputElement) => {
    const to = input.value.trim()
    if (!to || to === name) {
      input.value = name
      return setNote(null)
    }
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
      <Section title="Table options">
        <TextField key={name} label="Name" defaultValue={name} aria-label="Table name" spellCheck={false} onKeyDown={(e) => keepKeys(e)} onBlur={(e) => rename(e.currentTarget)} />
        <div className="grid-2">
          {TABLE_PARTS.map(([part, label]) => (
            <Checkbox key={part} label={label} checked={table[part]} onChange={(on) => change({ [part]: on })} />
          ))}
        </div>
        {note && <p className="ed-empty">{note}</p>}
      </Section>
    </>
  )
})

export const TableAltText = memo(function TableAltText({ engine, onRun }: { engine: SheetsEngine; onRun: Run }) {
  const { table } = useTable(engine)
  if (!table) return null
  const { name } = table
  return (
    <AltTextSection
      key={table.range}
      alt={table.alt}
      decorates={false}
      onChange={(alt) => {
        const editRevision = engine.editRevision
        engine.afterCommands(() => {
          if (engine.editRevision === editRevision) onRun({ cmd: 'tableAltText', name, alt })
        })
      }}
    />
  )
})

/* ───────────── Conditional formatting ───────────── */
