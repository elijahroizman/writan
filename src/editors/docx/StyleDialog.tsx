// The dialog that makes a style from the selection's look, or changes one.

import { AlignCenter, AlignJustify, AlignLeft, AlignRight, Bold, CaseUpper, Italic, Strikethrough, Underline } from 'lucide-react'
import { useMemo, useState } from 'react'
import { IconButton, NumberField, Segmented, SelectField, TextField } from '../../components/ui'
import type { ParaIndents, StyleAnswer, StyleDraft, StyleLook, StyleOption, WordEngine } from '../../engine/word/engine'
import { LINE_SPACINGS, useFontFamily, useThemeColors } from '../../engine/word/react'
import { ColorDots, TEXT_COLORS, Tools } from '../blocks'
import { Dialog } from '../../components/Dialog'
import { IndentFields, LetterSpacing } from './fields'
import { sortStyles } from './StyleMenu'

const TOGGLES = [
  ['bold', 'Bold', Bold],
  ['italic', 'Italic', Italic],
  ['underline', 'Underline', Underline],
  ['strike', 'Strikethrough', Strikethrough],
  ['smallCaps', 'Small caps', CaseUpper],
] as const

const ALIGNMENTS = [
  ['left', 'Align left', AlignLeft],
  ['center', 'Center', AlignCenter],
  ['right', 'Align right', AlignRight],
  ['justify', 'Justify', AlignJustify],
] as const

export function StyleDialog({ editor, id, options, onClose }: { editor: WordEngine; id: string | null; options: StyleOption[]; onClose: () => void }) {
  const fonts = useFontFamily().options
  const theme = useThemeColors()
  const [draft, setDraft] = useState<StyleDraft>(() => (id ? { id } : { name: freeName(options) }))
  const [taken, setTaken] = useState(false)
  // The engine says what the style would be like, with what it's based on filled in.
  const info = useMemo(() => editor.styleInfo(draft), [editor, draft])
  if (!info) return null
  const { look, character } = info

  const change = (by: Partial<StyleDraft>) => setDraft((d) => ({ ...d, ...by }))
  const set = (by: Partial<Omit<StyleLook, 'indents'>>) => setDraft((d) => ({ ...d, look: { ...d.look, ...by } }))
  const setIndents = (by: Partial<ParaIndents>) => setDraft((d) => ({ ...d, look: { ...d.look, indents: { ...d.look?.indents, ...by } } }))

  const same = sortStyles(options.filter((o) => !!o.character === character))
  // A style can't be based on itself, by way of others or not.
  const based = (o: StyleOption | undefined, seen = 0): boolean => !!o && seen < 50 && (o.styleId === id || based(options.find((p) => p.styleId === o.basedOn), seen + 1))
  const bases = same.filter((o) => !id || !based(o)).map((o) => ({ value: o.styleId, label: o.name }))
  const plain = character ? 'Paragraph’s style' : 'No style'
  const known = bases.some((b) => b.value === info.basedOn)

  const save = () => {
    const done = editor.run<StyleAnswer>({ cmd: 'saveStyle', draft })
    if (done.error === 'name') setTaken(true)
    else onClose()
  }

  return (
    <Dialog title={id ? `Edit ${info.name}` : 'New style'} save={id ? 'Save' : 'Create'} onClose={onClose} onSave={save}>
      {(!id || info.custom) && (
        <TextField label="Name" autoFocus={!id} maxLength={253} value={draft.name ?? info.name} onFocus={(e) => !id && e.currentTarget.select()} onChange={(e) => (change({ name: e.currentTarget.value }), setTaken(false))} />
      )}
      {taken && (
        <p className="share-error" role="alert">
          {draft.name?.trim() && !/[,;{}\\]/.test(draft.name) ? 'Another style has that name.' : 'Give it a name without commas, semicolons, braces or backslashes.'}
        </p>
      )}
      {!id && (
        <Segmented
          value={character ? 'text' : 'paragraph'}
          options={[
            { value: 'paragraph', label: 'Paragraph' },
            { value: 'text', label: 'Text' },
          ]}
          onChange={(kind) => setDraft(({ name }) => ({ name, character: kind === 'text' }))}
        />
      )}
      <SelectField label="Based on" value={known ? info.basedOn : ''} options={[{ value: '', label: plain }, ...bases]} onChange={(basedOn) => change({ basedOn })} />
      {!character && (
        <SelectField
          label="Next paragraph"
          value={info.next ?? ''}
          options={[{ value: '', label: 'Same style' }, ...same.filter((o) => o.styleId !== id).map((o) => ({ value: o.styleId, label: o.name }))]}
          onChange={(next) => change({ next })}
        />
      )}
      <div className="ed-font-row">
        <SelectField
          value={look.font ?? ''}
          options={[...(character ? [{ value: '', label: 'Paragraph’s font' }] : []), ...fonts.map((f) => ({ value: f, label: f }))]}
          onChange={(font) => set({ font })}
        />
        <NumberField label={<span className="sr-label">Font size</span>} value={look.size === null ? null : look.size / 2} precision={1} min={1} max={400} onCommit={(v) => set({ size: Math.round(v * 2) })} />
      </div>
      <Tools label="Text">
        {TOGGLES.map(([key, label, Icon]) => (
          <IconButton key={key} label={label} active={!!look[key]} onClick={() => set({ [key]: !look[key] })}>
            <Icon size={15} />
          </IconButton>
        ))}
      </Tools>
      <ColorDots label="Text color" value={look.color} colors={TEXT_COLORS} theme={theme} onChange={(color) => set({ color })} />
      <LetterSpacing value={look.spacing} onCommit={(spacing) => set({ spacing })} />
      {!character && (
        <>
          <Tools label="Alignment">
            {ALIGNMENTS.map(([align, label, Icon]) => (
              <IconButton key={align} label={label} active={look.align === align} onClick={() => set({ align })}>
                <Icon size={15} />
              </IconButton>
            ))}
          </Tools>
          <SelectField
            label="Line spacing"
            value={look.lineSpacing === null ? null : String(look.lineSpacing)}
            options={[...new Set([...LINE_SPACINGS, ...(look.lineSpacing === null ? [] : [look.lineSpacing])])].sort((a, b) => a - b).map((v) => ({ value: String(v), label: String(v) }))}
            onChange={(v) => set({ lineSpacing: Number(v) })}
            placeholder="Exact"
          />
          <IndentFields value={look.indents} set={setIndents} />
        </>
      )}
    </Dialog>
  )
}

/** “Style 1”, or the first number no style has. */
function freeName(options: StyleOption[]) {
  for (let n = 1; ; n++) if (!options.some((o) => o.name.toLowerCase() === `style ${n}`)) return `Style ${n}`
}
