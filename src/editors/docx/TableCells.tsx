// Merging and splitting a table's cells, its columns' widths and its header row, in the inspector's Table section.

import { Columns3, FoldHorizontal, StretchHorizontal, TableCellsMerge, TableCellsSplit } from 'lucide-react'
import { type ReactNode, useState } from 'react'
import { Checkbox, IconButton, NumberField, TableSizePicker } from '../../components/ui'
import type { TableState } from '../../engine/word/engine'
import { useDocxEditor } from '../../engine/word/react'
import { Tools } from '../blocks'
import { TWIPS_PER_INCH } from './fields'
import { useCommands } from './useCommands'

function useSetCells() {
  const editor = useDocxEditor()
  const ready = useCommands('Writan couldn’t change the table')
  return (set: object) =>
    void ready(() => {
      editor?.run({ cmd: 'tableCells', set })
      editor?.focus()
    })
}

export function TableCells({ table }: { table: TableState }) {
  const [splitting, setSplitting] = useState(false)
  const set = useSetCells()
  const button = (label: string, icon: ReactNode, change: object, disabled = false) => (
    <IconButton label={label} disabled={disabled} onMouseDown={(e) => e.preventDefault()} onClick={() => set(change)}>
      {icon}
    </IconButton>
  )
  return (
    <>
      <Tools label="Cells">
        {button('Merge cells', <TableCellsMerge size={15} />, { merge: true }, !table.cells)}
        <IconButton label="Split cell" active={splitting} aria-expanded={splitting} onMouseDown={(e) => e.preventDefault()} onClick={() => setSplitting(!splitting)}>
          <TableCellsSplit size={15} />
        </IconButton>
        {button('Make columns the same width', <Columns3 size={15} />, { even: true })}
        {button('Fit columns to their text', <FoldHorizontal size={15} />, { contents: true })}
        {button('Fit table to the page', <StretchHorizontal size={15} />, { fit: true })}
      </Tools>
      {splitting && (
        <TableSizePicker
          onPick={(rows, cols) => {
            setSplitting(false)
            set({ split: [rows, cols] })
          }}
        />
      )}
    </>
  )
}

export function TableWidths({ table }: { table: TableState }) {
  const editor = useDocxEditor()
  const set = useSetCells()
  return (
    <>
      <span className="field-caption">Column width, inches</span>
      <NumberField
        label={<span className="sr-label">Column width in inches</span>}
        value={table.columnWidth === null ? null : table.columnWidth / TWIPS_PER_INCH}
        precision={2}
        step={0.1}
        min={0.25}
        max={22}
        onCommit={(v) => set({ width: Math.round(v * TWIPS_PER_INCH) })}
        onEnter={() => editor?.focus()}
      />
      <Checkbox label="Repeat header row on each page" checked={table.headerRows} onChange={(headerRows) => set({ headerRows })} />
    </>
  )
}
