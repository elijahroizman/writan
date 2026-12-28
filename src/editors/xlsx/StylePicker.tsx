// Excel's styles for tables and PivotTables, as small pictures to pick from.

import { ChevronDown } from 'lucide-react'
import { memo, useState } from 'react'
import { Button } from '../../components/ui'
import type { PivotStyle } from '../../engine/sheets/pivot'

/** A small picture of a table in a style. */
const StylePicture = memo(function StylePicture({ style }: { style: PivotStyle }) {
  const look = ([fill, color]: [string | null, string | null]) => ({ background: fill ?? undefined, color: color ?? undefined })
  return (
    <table className="ed-table-picture" aria-hidden="true">
      <tbody>
        {([style.header, style.body, style.body, style.total] as const).map((part, r) => (
          <tr key={r}>
            {[0, 1, 2].map((c) => (
              <td key={c} style={{ ...look(part), ...(style.line && (r === 0 ? { borderBottom: `1px solid ${style.line}` } : r === 3 ? { borderTop: `1px solid ${style.line}` } : {})) }} />
            ))}
          </tr>
        ))}
      </tbody>
    </table>
  )
})

/** The style picked now, and under it all there are once it's opened. Picking the same one again takes it off. */
export function StylePicker({ label, value, read, onPick }: { label: string; value: string; read: () => PivotStyle[] | Promise<PivotStyle[]>; onPick: (style: string) => void }) {
  const [styles, setStyles] = useState<PivotStyle[] | null>(null)
  const shown = value.replace(/^(Pivot|Table)Style(?=[A-Z][a-z]+\d+$)/, '').replace(/(\d+)$/, ' $1') || 'No style'
  return (
    <>
      <Button block aria-expanded={!!styles} aria-label={`${label}: ${shown}`} onClick={() => (styles ? setStyles(null) : void Promise.resolve(read()).then(setStyles, () => {}))}>
        <span className="btn-label">{shown}</span>
        <ChevronDown size={14} />
      </Button>
      {styles && (
        <div className="table-looks ed-table-looks" role="group" aria-label={`${label}s`}>
          {styles.map((s) => (
            <button key={s.name} type="button" title={s.name} aria-label={s.name} aria-pressed={s.name === value} className={`table-look ${s.name === value ? 'on' : ''}`} onClick={() => onPick(s.name === value ? '' : s.name)}>
              <StylePicture style={s} />
            </button>
          ))}
        </div>
      )}
    </>
  )
}
