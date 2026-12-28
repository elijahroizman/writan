// What the inspector's Paragraph section opens for the selected paragraphs: borders and shading, tab stops,
// and what keeps them together on a page. The engine's code for these loads on demand.

import { ArrowRightToLine, FoldVertical, PanelBottom, PanelLeft, PanelRight, PanelTop, Plus, Rows2, Square, SquareDashed, Trash2 } from 'lucide-react'
import { useMemo, useState, type ReactNode } from 'react'
import { Button, Checkbox, IconButton, NumberField, SelectField } from '../../components/ui'
import type { ParaFormat, ParaSide, TabStop } from '../../engine/word/engine'
import { useDocxEditor, useThemeColors, useWordSelector } from '../../engine/word/react'
import { showError } from '../../lib/platform'
import { ColorDots, TEXT_COLORS, Tools } from '../blocks'
import { LINES } from './borderLines'
import { TWIPS_PER_INCH } from './fields'

type Panel = 'borders' | 'tabs' | 'keep'

const PANELS: [Panel, string, ReactNode][] = [
  ['borders', 'Borders and shading', <Square size={15} key="b" />],
  ['tabs', 'Tab stops', <ArrowRightToLine size={15} key="t" />],
  ['keep', 'Keep together', <FoldVertical size={15} key="k" />],
]

export function ParagraphFormat() {
  const editor = useDocxEditor()
  const [open, setOpen] = useState<Panel | null>(null)
  const show = async (panel: Panel) => {
    if (open === panel) return setOpen(null)
    try {
      await editor?.loadCommands()
    } catch {
      return showError('Check your internet connection and try again.', 'Writan couldn’t load these settings')
    }
    setOpen(panel)
  }
  return (
    <>
      <Tools>
        {PANELS.map(([panel, label, icon]) => (
          <IconButton key={panel} label={label} active={open === panel} aria-expanded={open === panel} disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => void show(panel)}>
            {icon}
          </IconButton>
        ))}
      </Tools>
      {open && <Open panel={open} />}
    </>
  )
}

function Open({ panel }: { panel: Panel }) {
  const editor = useDocxEditor()
  const packed = useWordSelector((e) => e.doc.paraFormat() ?? '', '')
  const format = useMemo(() => (packed ? (JSON.parse(packed) as ParaFormat) : null), [packed])
  if (!format) return null
  const set = (set: Partial<ParaFormat>) => void editor?.run({ cmd: 'paraFormat', set })
  // Hands the keyboard back to the document, as the rest of the inspector does.
  const back = () => editor?.focus()
  const keep = (by: Partial<ParaFormat>) => (set(by), back())
  if (panel === 'borders') return <Borders format={format} set={set} back={back} />
  if (panel === 'tabs') return <Tabs stops={format.tabs ?? []} differ={!!format.tabsDiffer} set={(tabs) => set({ tabs })} back={back} />
  return (
    <>
      <Checkbox label="Keep with next" checked={!!format.keepNext} onChange={(keepNext) => keep({ keepNext })} />
      <Checkbox label="Keep lines together" checked={!!format.keepLines} onChange={(keepLines) => keep({ keepLines })} />
      <Checkbox label="Start on a new page" checked={!!format.pageBreakBefore} onChange={(pageBreakBefore) => keep({ pageBreakBefore })} />
    </>
  )
}

const SIDES: [ParaSide['side'], string, ReactNode][] = [
  ['top', 'Top border', <PanelTop size={15} key="t" />],
  ['bottom', 'Bottom border', <PanelBottom size={15} key="b" />],
  ['left', 'Left border', <PanelLeft size={15} key="l" />],
  ['right', 'Right border', <PanelRight size={15} key="r" />],
  ['between', 'Border between paragraphs', <Rows2 size={15} key="i" />],
]
const NAMES = { top: 'Top', bottom: 'Bottom', left: 'Left', right: 'Right', between: 'Between' }
const BOX = ['top', 'bottom', 'left', 'right'] as const

/** Light colors that text stays readable on. */
const SHADES = [
  { hex: 'F2F2F2', name: 'Light gray' },
  { hex: 'DDEBF7', name: 'Light blue' },
  { hex: 'E2EFDA', name: 'Light green' },
  { hex: 'FFF2CC', name: 'Light yellow' },
  { hex: 'FCE4D6', name: 'Light orange' },
  { hex: 'EADCF4', name: 'Light purple' },
]

function Borders({ format, set, back }: { format: ParaFormat; set: (set: Partial<ParaFormat>) => void; back: () => void }) {
  const on = format.borders ?? []
  // What the next side gets: as the ones there, or as last chosen.
  const [last, setLast] = useState<Omit<ParaSide, 'side'>>({ line: 'single', size: 4, color: 'auto' })
  // Which side the line, width and color are for: one of them, or all.
  const [picked, setPicked] = useState<ParaSide['side'] | null>(null)
  const theme = useThemeColors()
  const only = on.find((s) => s.side === picked)
  const shown = only ?? on[0]
  const look = shown ? { line: shown.line, size: shown.size, color: shown.color } : last
  const line = (by: Partial<typeof look>) => {
    const next = { ...look, ...by }
    setLast(next)
    if (on.length) set({ borders: (only ? [only] : on).map(({ side, space }) => ({ ...next, side, space })) })
  }
  // In the order the buttons have them.
  const sides = SIDES.flatMap(([side]) => on.filter((s) => s.side === side))
  const has = (side: ParaSide['side']) => on.some((s) => s.side === side)
  const boxed = BOX.every(has)
  const put = (sides: readonly ParaSide['side'][], there: boolean) => set({ borders: sides.map((side) => ({ ...look, side, ...(there ? {} : { line: 'none' }) })) })
  return (
    <>
      <Tools label="Borders">
        <IconButton label="Box" active={boxed} onMouseDown={(e) => e.preventDefault()} onClick={() => put(BOX, !boxed)}>
          <Square size={15} />
        </IconButton>
        {SIDES.map(([side, label, icon]) => (
          <IconButton key={side} label={label} active={has(side)} onMouseDown={(e) => e.preventDefault()} onClick={() => put([side], !has(side))}>
            {icon}
          </IconButton>
        ))}
        <IconButton label="No borders" disabled={!on.length && !!format.borders} onMouseDown={(e) => e.preventDefault()} onClick={() => put([...BOX, 'between'], false)}>
          <SquareDashed size={15} />
        </IconButton>
      </Tools>
      {sides.length > 1 && (
        <SelectField
          label="Side"
          value={only?.side ?? 'all'}
          options={[{ value: 'all', label: 'All' }, ...sides.map(({ side }) => ({ value: side, label: NAMES[side] }))]}
          onChange={(side) => setPicked(side === 'all' ? null : (side as ParaSide['side']))}
        />
      )}
      <div className="ed-font-row">
        <SelectField label="Line" value={look.line} options={LINES.some((l) => l.value === look.line) ? LINES : [...LINES, { value: look.line, label: 'Other' }]} onChange={(v) => line({ line: v, size: Math.max(look.size, LINES.find((l) => l.value === v)?.size ?? 0) })} onPicked={back} />
        <NumberField label={<span className="sr-label">Width in points</span>} value={look.size / 8} precision={2} step={0.25} min={0.25} max={12} onCommit={(v) => line({ size: Math.round(v * 8) })} onEnter={back} />
      </div>
      {sides.length > 0 && (
        <>
          <span className="field-caption">Distance from text, points</span>
          <div className="grid-2">
            {sides.map((s) => (
              <NumberField key={s.side} label={NAMES[s.side]} value={s.space ?? 0} min={0} max={31} onCommit={(space) => set({ borders: [{ ...s, space }] })} onEnter={back} />
            ))}
          </div>
        </>
      )}
      <ColorDots label="Border color" value={look.color === 'auto' ? '000000' : look.color} colors={TEXT_COLORS} theme={theme} onChange={(color) => line({ color })} />
      <span className="field-caption">Shading</span>
      <ColorDots label="Shading" value={format.shading} colors={SHADES} theme={theme} onChange={(shading) => set({ shading })}>
        <IconButton label="No shading" size="sm" disabled={format.shading === ''} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ shading: '' })}>
          <SquareDashed size={14} />
        </IconButton>
      </ColorDots>
    </>
  )
}

const KINDS = [
  { value: 'left', label: 'Left' },
  { value: 'center', label: 'Center' },
  { value: 'right', label: 'Right' },
  { value: 'decimal', label: 'Decimal' },
]
const LEADERS = [
  { value: 'none', label: 'None' },
  { value: 'dot', label: '. . . .' },
  { value: 'hyphen', label: '- - - -' },
  { value: 'underscore', label: '____' },
]

function Tabs({ stops: all, differ, set, back }: { stops: TabStop[]; differ: boolean; set: (stops: TabStop[]) => void; back: () => void }) {
  // One moved to where another is takes its place.
  const change = (i: number, by: Partial<TabStop>) => set(all.flatMap((t, k) => (k === i ? { ...t, ...by } : t.at === by.at ? [] : t)))
  // Half an inch past the last, as the stops nobody set are.
  const next = Math.min(((all.at(-1)?.at ?? 0) + TWIPS_PER_INCH / 2) | 0, 22 * TWIPS_PER_INCH)
  // Rows go by their order: a stop's place is what's being typed.
  return (
    <>
      <span className="field-caption">{differ ? 'Shared tab stops, inches' : 'Tab stops, inches'}</span>
      {all.map((t, i) => (
        <div className="ed-tab-row" key={i}>
          <NumberField label={<span className="sr-label">Position in inches</span>} value={t.at / TWIPS_PER_INCH} precision={2} step={0.25} min={-22} max={22} takesOnLeave onCommit={(v) => change(i, { at: Math.round(v * TWIPS_PER_INCH) })} onEnter={back} />
          <SelectField label={<span className="sr-label">Alignment</span>} value={t.kind} options={KINDS.some((k) => k.value === t.kind) ? KINDS : [...KINDS, { value: t.kind, label: t.kind === 'bar' ? 'Bar' : t.kind }]} onChange={(kind) => change(i, { kind })} onPicked={back} />
          <SelectField label={<span className="sr-label">Leader</span>} value={t.leader} options={LEADERS.some((l) => l.value === t.leader) ? LEADERS : [...LEADERS, { value: t.leader, label: 'Other' }]} onChange={(leader) => change(i, { leader })} onPicked={back} />
          <IconButton label="Remove tab stop" size="sm" onMouseDown={(e) => e.preventDefault()} onClick={() => set(all.filter((_, k) => k !== i))}>
            <Trash2 size={14} />
          </IconButton>
        </div>
      ))}
      <Button block onMouseDown={(e) => e.preventDefault()} onClick={() => set([...all, { at: next, kind: 'left', leader: 'none' }])}>
        <Plus size={14} /> Add tab stop
      </Button>
    </>
  )
}
