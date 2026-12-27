// The dialog that makes a table style, or changes one: how each part of a table in it looks.

import '../../components/share.css'
import { AlignCenter, AlignLeft, AlignRight, Bold, Italic, PanelBottom, PanelLeft, PanelRight, PanelTop, Rows2, Columns2, Square, SquareDashed } from 'lucide-react'
import { useMemo, useState } from 'react'
import { Button, IconButton, Modal, NumberField, SelectField, TextField } from '../../components/ui'
import type { StyleAnswer, TablePartLook, TableState, TableStyleDraft, TableStyleInfo, WordEngine } from '../../engine/word/engine'
import { useFontFamily } from '../../engine/word/react'
import { ColorDots, TEXT_COLORS, Tools } from '../blocks'
import { LINES } from './borderLines'
import { PARTS } from './tableLooks'
import { TablePicture } from './TableStyles'

const FILLS = [
  { hex: 'F2F2F2', name: 'Light gray' },
  { hex: 'DDEBF7', name: 'Light blue' },
  { hex: 'E2EFDA', name: 'Light green' },
  { hex: 'FFF2CC', name: 'Light yellow' },
  { hex: '1F3864', name: 'Dark blue' },
  { hex: '404040', name: 'Dark gray' },
]
const SIDES = [
  ['top', 'Top border', PanelTop],
  ['bottom', 'Bottom border', PanelBottom],
  ['left', 'Left border', PanelLeft],
  ['right', 'Right border', PanelRight],
  ['insideH', 'Borders between rows', Rows2],
  ['insideV', 'Borders between columns', Columns2],
] as const
const ALIGNMENTS = [
  ['left', 'Align left', AlignLeft],
  ['center', 'Center', AlignCenter],
  ['right', 'Align right', AlignRight],
] as const

export function TableStyleDialog({ editor, id, names, on, onClose }: { editor: WordEngine; id: string | null; names: string[]; on: TableState['look']; onClose: () => void }) {
  const fonts = useFontFamily().options
  const [draft, setDraft] = useState<TableStyleDraft>(() => (id ? { id } : { name: freeName(names) }))
  const [part, setPart] = useState('wholeTable')
  const [taken, setTaken] = useState(false)
  // What the next border gets when the part has none.
  const [last, setLast] = useState({ line: 'single', size: 4, color: 'auto' })
  // The engine says what the style would be like, with what it's based on filled in.
  const info = useMemo(() => JSON.parse(editor.doc.tableStyleInfo(JSON.stringify(draft)) ?? 'null') as TableStyleInfo | null, [editor, draft])
  if (!info) return null
  const look = info.parts[part] ?? {}
  const lines = (look.borders ?? []).filter((b) => b.line !== 'none')
  const line = lines[0] ? { line: lines[0].line, size: lines[0].size, color: lines[0].color } : last

  const set = (by: TablePartLook) =>
    setDraft((d) => {
      const was = d.parts?.[part]
      const borders = by.borders && [...(was?.borders ?? []).filter((b) => !by.borders!.some((n) => n.side === b.side)), ...by.borders]
      return { ...d, parts: { ...d.parts, [part]: { ...was, ...by, ...(borders ? { borders } : {}) } } }
    })
  const has = (side: string) => lines.some((b) => b.side === side)
  const put = (sides: string[], there: boolean) => set({ borders: sides.map((side) => ({ ...line, side, ...(there ? {} : { line: 'none' }) })) })
  const draw = (by: Partial<typeof line>) => {
    const next = { ...line, ...by }
    setLast(next)
    if (lines.length) set({ borders: lines.map(({ side }) => ({ ...next, side })) })
  }
  const all = SIDES.map(([side]) => side as string)

  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog style-dialog list-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="table-style-title"
        onSubmit={(e) => {
          e.preventDefault()
          const done = editor.run<StyleAnswer>({ cmd: 'saveTableStyle', draft })
          if (done.error === 'name') return setTaken(true)
          onClose()
        }}
      >
        <div className="dialog-text">
          <h2 id="table-style-title">{id ? `Edit ${info.name}` : 'New table style'}</h2>
        </div>
        <div className="list-columns">
          <div>
            <div className="list ed-list" role="group" aria-label="Parts">
              {PARTS.map((p) => (
                <button key={p.id} type="button" className={`list-item ${p.id === part ? 'active' : ''}`} aria-pressed={p.id === part} onClick={() => setPart(p.id)}>
                  <span className="label">{p.label}</span>
                </button>
              ))}
            </div>
          </div>
          <div className="style-fields">
            {(!id || info.custom) && <TextField label="Name" autoFocus={!id} maxLength={253} value={draft.name ?? info.name} onFocus={(e) => !id && e.currentTarget.select()} onChange={(e) => (setDraft({ ...draft, name: e.currentTarget.value }), setTaken(false))} />}
            {taken && (
              <p className="share-error" role="alert">
                {draft.name?.trim() && !/[,;{}\\]/.test(draft.name) ? 'Another style has that name.' : 'Give it a name without commas, semicolons, braces or backslashes.'}
              </p>
            )}
            <TablePicture parts={info.parts} on={on} rows={5} cols={4} text />
            <div className="ed-font-row">
              <SelectField value={look.font ?? ''} options={[{ value: '', label: 'Text’s font' }, ...[...new Set([...fonts, ...(look.font ? [look.font] : [])])].map((f) => ({ value: f, label: f }))]} onChange={(font) => set({ font })} />
              <NumberField label={<span className="sr-label">Font size</span>} value={look.size ? look.size / 2 : null} precision={1} min={1} max={400} onCommit={(v) => set({ size: Math.round(v * 2) })} />
            </div>
            <Tools label="Text">
              <IconButton label="Bold" active={!!look.bold} onClick={() => set({ bold: !look.bold })}>
                <Bold size={15} />
              </IconButton>
              <IconButton label="Italic" active={!!look.italic} onClick={() => set({ italic: !look.italic })}>
                <Italic size={15} />
              </IconButton>
              {ALIGNMENTS.map(([align, label, Icon]) => (
                <IconButton key={align} label={label} active={look.align === align} onClick={() => set({ align })}>
                  <Icon size={15} />
                </IconButton>
              ))}
            </Tools>
            <SelectField
              label="Text in cells"
              value={String(look.valign ?? 0)}
              options={[
                { value: '0', label: 'At the top' },
                { value: '1', label: 'In the middle' },
                { value: '2', label: 'At the bottom' },
              ]}
              onChange={(v) => set({ valign: Number(v) })}
            />
            <ColorDots label="Text color" value={look.color} colors={[...TEXT_COLORS.slice(0, 5), { hex: 'FFFFFF', name: 'White' }]} onChange={(color) => set({ color })}>
              <IconButton label="Text’s own color" size="sm" disabled={!look.color} onClick={() => set({ color: '' })}>
                <SquareDashed size={14} />
              </IconButton>
            </ColorDots>
            <span className="field-caption">Shading</span>
            <ColorDots label="Shading" value={look.fill} colors={FILLS} onChange={(fill) => set({ fill })}>
              <IconButton label="No shading" size="sm" disabled={look.fill === ''} onClick={() => set({ fill: '' })}>
                <SquareDashed size={14} />
              </IconButton>
            </ColorDots>
            <Tools label="Borders">
              <IconButton label="All borders" active={all.every(has)} onClick={() => put(all, !all.every(has))}>
                <Square size={15} />
              </IconButton>
              {SIDES.map(([side, label, Icon]) => (
                <IconButton key={side} label={label} active={has(side)} onClick={() => put([side], !has(side))}>
                  <Icon size={15} />
                </IconButton>
              ))}
            </Tools>
            <div className="ed-font-row">
              <SelectField label="Line" value={line.line} options={LINES} onChange={(v) => draw({ line: v, size: Math.max(line.size, LINES.find((l) => l.value === v)?.size ?? 0) })} />
              <NumberField label={<span className="sr-label">Width in points</span>} value={line.size / 8} precision={2} step={0.25} min={0.25} max={12} onCommit={(v) => draw({ size: Math.round(v * 8) })} />
            </div>
            <ColorDots label="Border color" value={line.color === 'auto' ? '000000' : line.color} colors={TEXT_COLORS} onChange={(color) => draw({ color })} />
          </div>
        </div>
        <div className="dialog-actions">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit">
            {id ? 'Save' : 'Create'}
          </Button>
        </div>
      </form>
    </Modal>
  )
}

/** “Table style 1”, or the first number none has. */
function freeName(names: string[]) {
  for (let n = 1; ; n++) if (!names.some((s) => s.toLowerCase() === `table style ${n}`)) return `Table style ${n}`
}
