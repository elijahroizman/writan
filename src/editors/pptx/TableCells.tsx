// Merging and splitting a table's cells, and their fill and borders, in the inspector's Table section. They're for the cells
// selected in it, the one with the caret, or all of a table that's selected as a whole.

import { Square, TableCellsMerge, TableCellsSplit } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { ColorField, IconButton, NumberField, SelectField, TableSizePicker } from '../../components/ui'
import type { LineLook } from '../../engine/looks'
import { useEngineSelector } from '../../engine/selector'
import type { CellsLook, SlidesEngine } from '../../engine/slides/engine'
import { Tools } from '../blocks'
import { useThemeColors } from './themeColors'
import { DASHES, withOpacity } from '../shapes/looks'
import { FillFields } from '../shapes/LookFields'
import { SIDES } from '../tableBorders'

/** How the cells selected in a table look, or all of one that's selected as a whole; null while `on` is false. */
export function useCells(engine: SlidesEngine, on: boolean): CellsLook | null {
  const json = useEngineSelector(engine, (e) => (on ? e.tableCellsJson() : 'null'), 'null')
  return useMemo(() => JSON.parse(json) as CellsLook | null, [json])
}

export function TableCells({ engine }: { engine: SlidesEngine }) {
  useEffect(() => {
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
  }, [engine])
  const look = useCells(engine, true)
  const theme = useThemeColors(engine)
  const [splitting, setSplitting] = useState(false)
  // What the next border gets when the cells have none.
  const [last, setLast] = useState({ color: '#000000', width: 1, dash: 'solid' })
  if (!look) return null
  const run = (cmd: Record<string, unknown> & { cmd: string }) => {
    if (engine.commandsHere) engine.run(cmd)
    else void engine.loadCommands().then(() => !engine.disposed && engine.run(cmd))
  }
  const there = (side: string) => look.borders[side] !== undefined
  const lines = Object.entries(look.borders).filter((b): b is [string, LineLook] => !!b[1] && b[1].fill.kind !== 'none')
  const has = (side: string) => lines.some((b) => b[0] === side)
  const first = lines[0]?.[1]
  const line = first ? { color: first.fill.kind === 'color' ? withOpacity(first.fill.hex, 100) : last.color, width: first.width, dash: first.dash } : last
  const put = (sides: string[], on: boolean) => run({ cmd: 'cellBorders', sides, line: on ? { ...line, drawn: true } : null })
  // The borders there are keep the rest of how they look.
  const draw = (by: Partial<typeof line>) => {
    setLast({ ...line, ...by })
    run({ cmd: 'cellBorders', sides: Object.keys(look.borders), line: by })
  }
  const all = SIDES.map((s) => s[0]).filter(there)
  const keep = (e: React.MouseEvent) => e.preventDefault()
  return (
    <>
      <Tools label="Cells">
        <IconButton label="Merge cells" disabled={!look.canMerge} onMouseDown={keep} onClick={() => run({ cmd: 'mergeCells' })}>
          <TableCellsMerge size={15} />
        </IconButton>
        <IconButton label="Split cell" disabled={!look.one} active={splitting && look.one} aria-expanded={splitting && look.one} onMouseDown={keep} onClick={() => setSplitting(!splitting)}>
          <TableCellsSplit size={15} />
        </IconButton>
      </Tools>
      {splitting && look.one && (
        <TableSizePicker
          onPick={(rows, cols) => {
            setSplitting(false)
            run({ cmd: 'splitCell', rows, cols })
          }}
        />
      )}
      <FillFields label="Cell fill" look={look.fill} kinds={['none', 'color']} accent={engine.theme.colors.accent1} theme={theme} onChange={(fill) => run({ cmd: 'cellFill', fill })} />
      <Tools label="Borders">
        <IconButton label="All borders" active={all.every(has)} onMouseDown={keep} onClick={() => put(all, !all.every(has))}>
          <Square size={15} />
        </IconButton>
        {SIDES.map(([side, label, Icon]) => (
          <IconButton key={side} label={label} active={has(side)} disabled={!there(side)} onMouseDown={keep} onClick={() => put([side], !has(side))}>
            <Icon size={15} />
          </IconButton>
        ))}
      </Tools>
      <div className="ed-font-row">
        <SelectField label="Line" value={line.dash} options={DASHES} onChange={(dash) => draw({ dash })} />
        <NumberField label={<span className="sr-label">Border width in points</span>} value={line.width} precision={2} step={0.25} min={0.25} max={12} onCommit={(width) => draw({ width })} />
      </div>
      <ColorField value={line.color} label="Border color" theme={theme} onChange={(hex) => draw({ color: `#${hex}` })} />
    </>
  )
}
