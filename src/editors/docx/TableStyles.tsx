// The table styles in the inspector's Table section: which one the table is in, the ones there are to pick, and which
// parts of the table have their looks. The engine's code loads on demand.

import { ChevronDown } from 'lucide-react'
import { memo, useState } from 'react'
import { Button, Checkbox } from '../../components/ui'
import type { TablePart, TableState, TableStyleInfo } from '../../engine/word/engine'
import { useDocxEditor } from '../../engine/word/react'
import { cellStyle, USUAL } from './tableLooks'
import { useCommands } from './useCommands'

const FLAGS: [TablePart, string][] = [
  ['firstRow', 'Header row'],
  ['firstColumn', 'First column'],
  ['lastRow', 'Total row'],
  ['lastColumn', 'Last column'],
  ['bandedRows', 'Row bands'],
  ['bandedColumns', 'Column bands'],
]

/** A small picture of a table in a style. */
const TablePicture = memo(function TablePicture({ parts }: { parts: TableStyleInfo['parts'] }) {
  return (
    <table className="ed-table-picture" aria-hidden="true">
      <tbody>
        {Array.from({ length: 4 }, (_, r) => (
          <tr key={r}>
            {Array.from({ length: 4 }, (_, c) => (
              <td key={c} style={cellStyle(parts, USUAL, r, c, 4, 4)} />
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
})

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
        <div className="table-looks ed-table-looks" role="group" aria-label="Table styles">
          {styles.map((s) => (
            <button key={s.id} type="button" title={s.name} aria-label={s.name} aria-pressed={s.id === table.style} className={`table-look ${s.id === table.style ? 'on' : ''}`} onMouseDown={(e) => e.preventDefault()} onClick={() => run({ cmd: 'tableLook', style: s.id })}>
              <TablePicture parts={s.parts} />
            </button>
          ))}
        </div>
      )}
      <div className="grid-2">
        {FLAGS.map(([part, label]) => (
          <Checkbox key={part} label={label} checked={table.look[part]} onChange={(on) => run({ cmd: 'tableLook', part, on })} />
        ))}
      </div>
    </>
  )
}
