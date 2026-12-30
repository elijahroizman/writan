// The table styles in the inspector's Table section: which one the table is in, the ones there are to pick, and which
// parts of the table have their looks. The engine's code and style gallery load on demand.

import { ChevronDown } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'
import { Button, Checkbox } from '../../components/ui'
import type { TablePart, TableState, TableStyleInfo } from '../../engine/word/engine'
import { useDocxEditor } from '../../engine/word/react'
import { useCommands } from './useCommands'

const TableStyleGallery = lazy(() => import('./TableStyleGallery').then((m) => ({ default: m.TableStyleGallery })))

const FLAGS: [TablePart, string][] = [
  ['firstRow', 'Header row'],
  ['lastRow', 'Total row'],
]
const MORE_FLAGS: typeof FLAGS = [
  ['firstColumn', 'First column'],
  ['lastColumn', 'Last column'],
  ['bandedRows', 'Row bands'],
  ['bandedColumns', 'Column bands'],
]

export function TableStyles({ table }: { table: TableState }) {
  const editor = useDocxEditor()
  const [styles, setStyles] = useState<TableStyleInfo[] | null>(null)
  const read = () => setStyles(JSON.parse(editor?.doc.tableStyles() ?? '[]') as TableStyleInfo[])
  const ready = useCommands('Writan couldn’t load the table styles')
  const run = (cmd: { cmd: string; [key: string]: unknown }) =>
    void ready(() => {
      editor?.run(cmd)
      if (styles) read()
      editor?.focus()
    })
  return (
    <>
      <Button block className="ed-table-style" aria-expanded={!!styles} aria-label={`Table style: ${table.styleName ?? 'none'}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (styles ? setStyles(null) : void ready(read))}>
        <span className="btn-label">{table.styleName ?? 'No style'}</span>
        <ChevronDown size={14} />
      </Button>
      {styles && (
        <Suspense fallback={null}>
          <TableStyleGallery styles={styles} table={table} onPick={(style) => run({ cmd: 'tableLook', style })} />
        </Suspense>
      )}
    </>
  )
}

/** Which parts of the table the style gives their own look: its first and last row, or `more`. */
export function TableParts({ table, more }: { table: TableState; more?: boolean }) {
  const editor = useDocxEditor()
  const ready = useCommands('Writan couldn’t change the table')
  const set = (part: TablePart, on: boolean) =>
    void ready(() => {
      editor?.run({ cmd: 'tableLook', part, on })
      editor?.focus()
    })
  return (
    <div className="grid-2">
      {(more ? MORE_FLAGS : FLAGS).map(([part, label]) => (
        <Checkbox key={part} label={label} checked={table.look[part]} onChange={(on) => set(part, on)} />
      ))}
    </div>
  )
}
