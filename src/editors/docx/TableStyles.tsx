// The table styles in the inspector's Table section: which one the table is in, the ones there are to pick, which
// parts of the table have their looks, and making, changing and deleting styles. The engine's code loads on demand.

import { ChevronDown, MoreHorizontal, Pencil, Plus, Trash2 } from 'lucide-react'
import { lazy, memo, Suspense, useState } from 'react'
import { Button, Checkbox, IconButton, PopoverMenu } from '../../components/ui'
import type { TablePart, TableState, TableStyleInfo } from '../../engine/word/engine'
import { useDocxEditor } from '../../engine/word/react'
import { showError } from '../../lib/platform'
import { cellStyle, USUAL } from './tableLooks'

const TableStyleDialog = lazy(() => import('./TableStyleDialog').then((m) => ({ default: m.TableStyleDialog })))

const FLAGS: [TablePart, string][] = [
  ['firstRow', 'Header row'],
  ['firstColumn', 'First column'],
  ['lastRow', 'Total row'],
  ['lastColumn', 'Last column'],
  ['bandedRows', 'Row bands'],
  ['bandedColumns', 'Column bands'],
]

/** A small picture of a table in a style. */
export const TablePicture = memo(function TablePicture({ parts, on, rows = 4, cols = 4, text }: { parts: TableStyleInfo['parts']; on: TableState['look']; rows?: number; cols?: number; text?: boolean }) {
  return (
    <table className={`ed-table-picture ${text ? 'large' : ''}`} aria-hidden="true">
      <tbody>
        {Array.from({ length: rows }, (_, r) => (
          <tr key={r}>
            {Array.from({ length: cols }, (_, c) => (
              <td key={c} style={cellStyle(parts, on, r, c, rows, cols)}>
                {text ? 'Text' : null}
              </td>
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
  const [menu, setMenu] = useState<{ x: number; y: number; align: 'end'; opener: HTMLElement } | null>(null)
  const [dialog, setDialog] = useState<{ id: string | null } | null>(null)
  const current = styles?.find((s) => s.id === table.style)
  const read = () => setStyles(JSON.parse(editor?.doc.tableStyles() ?? '[]') as TableStyleInfo[])
  // The code comes with the first use, and then only for the table the caret was in.
  const ready = async (then: () => void) => {
    if (!editor) return
    const at = editor.doc.selection()
    try {
      await editor.loadCommands()
    } catch {
      return showError('Check your internet connection and try again.', 'Writan couldn’t load the table styles')
    }
    if (!editor.disposed && editor.doc.selection() === at) then()
  }
  const run = (cmd: { cmd: string; [key: string]: unknown }) =>
    void ready(() => {
      editor?.run(cmd)
      if (styles) read()
      editor?.focus()
    })
  return (
    <>
      <div className="ed-style-row">
        <Button aria-expanded={!!styles} aria-label={`Table style: ${table.styleName ?? 'none'}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (styles ? setStyles(null) : void ready(read))}>
          <span className="btn-label">{table.styleName ?? 'No style'}</span>
          <ChevronDown size={14} />
        </Button>
        <IconButton
          label="Change table styles"
          aria-haspopup="menu"
          aria-expanded={!!menu}
          onClick={(e) => {
            const rect = e.currentTarget.getBoundingClientRect()
            const anchor = { x: rect.right, y: rect.bottom + 4, align: 'end' as const, opener: e.currentTarget }
            void ready(() => (read(), setMenu(anchor)))
          }}
        >
          <MoreHorizontal size={15} />
        </IconButton>
      </div>
      {styles && (
        <div className="table-looks ed-table-looks" role="group" aria-label="Table styles">
          {styles.map((s) => (
            <button key={s.id} type="button" title={s.name} aria-label={s.name} aria-pressed={s.id === table.style} className={`table-look ${s.id === table.style ? 'on' : ''}`} onMouseDown={(e) => e.preventDefault()} onClick={() => run({ cmd: 'tableLook', style: s.id })}>
              <TablePicture parts={s.parts} on={USUAL} />
            </button>
          ))}
        </div>
      )}
      <div className="grid-2">
        {FLAGS.map(([part, label]) => (
          <Checkbox key={part} label={label} checked={table.look[part]} onChange={(on) => run({ cmd: 'tableLook', part, on })} />
        ))}
      </div>
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            { label: 'New table style…', icon: <Plus size={14} />, onSelect: () => setDialog({ id: null }) },
            ...(current ? [{ label: 'Edit table style…', icon: <Pencil size={14} />, onSelect: () => setDialog({ id: current.id }) }] : []),
            ...(current?.custom ? [{ label: 'Delete table style', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => run({ cmd: 'saveTableStyle', draft: { id: current.id, delete: true } }) }] : []),
          ]}
        />
      )}
      {dialog && editor && styles && (
        <Suspense fallback={null}>
          <TableStyleDialog
            editor={editor}
            id={dialog.id}
            names={styles.map((s) => s.name)}
            on={table.look}
            onClose={() => {
              setDialog(null)
              if (!editor.disposed) read()
              editor.focus()
            }}
          />
        </Suspense>
      )}
    </>
  )
}
