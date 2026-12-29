// The table style gallery shown when the Table style dropdown is opened in the inspector.

import { memo } from 'react'
import type { TableState, TableStyleInfo } from '../../engine/word/engine'
import { LookGrid } from '../blocks'
import { cellStyle, USUAL } from './tableLooks'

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

export function TableStyleGallery({
  styles,
  table,
  onPick,
}: {
  styles: TableStyleInfo[]
  table: TableState
  onPick: (style: string) => void
}) {
  return (
    <LookGrid
      label="Table styles"
      scroll
      looks={styles.map((s) => ({
        id: s.id,
        name: s.name,
        on: s.id === table.style,
        picture: <TablePicture parts={s.parts} />,
        onPick: () => onPick(s.id),
      }))}
    />
  )
}
