// The dialog that changes how a list numbers its levels, or makes a list that does it another way.

import { useState } from 'react'
import { Button, Checkbox, Modal, NumberField, SelectField, TextField } from '../../components/ui'
import type { LevelDraft, ListLook, StyleOption, WordEngine } from '../../engine/word/engine'
import { TWIPS_PER_INCH } from './fields'
import { above, FORMATS, parts, PRESETS, sample } from './lists'
import { sortStyles } from './StyleMenu'

const SIDES = [
  { value: 'left', label: 'Left' },
  { value: 'center', label: 'Center' },
  { value: 'right', label: 'Right' },
]
const AFTER = [
  { value: 'tab', label: 'Tab' },
  { value: 'space', label: 'Space' },
  { value: 'nothing', label: 'Nothing' },
]

export function ListDialog({ editor, styles, onClose }: { editor: WordEngine; styles: StyleOption[]; onClose: () => void }) {
  const [look] = useState(() => JSON.parse(editor.doc.listLook() ?? 'null') as ListLook | null)
  const [at, setAt] = useState(look?.level ?? 0)
  // Only what's changed goes back, so what the dialog doesn't show of a level stays.
  const [changes, setChanges] = useState<LevelDraft[]>(() => (look ? look.levels.map(() => ({})) : PRESETS[0].levels))
  const levels = changes.map((c, i) => ({ ...look?.levels[i], ...c }))
  const level = levels[at]
  const { before, numbers, after } = parts(level.text ?? '')
  const bullet = level.format === 'bullet'

  const set = (by: LevelDraft) => setChanges((all) => all.map((l, i) => (i === at ? { ...l, ...by } : l)))
  const write = (by: Partial<ReturnType<typeof parts>>) => {
    // What's written on a level that has no label yet goes around its number.
    const to = { before, numbers: numbers || (level.text || level.format === 'none' ? '' : `%${at + 1}`), after, ...by }
    set({ text: to.before + to.numbers + to.after })
  }
  const setFormat = (format: string) => {
    // A bullet, no number and a number each have a label of their own to start from, as in the engine.
    const kind = (f?: string) => (f === 'bullet' || f === 'none' ? f : '')
    // Digits whatever the format would hide the one picked.
    const legal = !!level.legal && format.startsWith('decimal')
    if (kind(format) === kind(level.format) && level.text) return set({ format, legal })
    set({ format, legal, text: { bullet: '•', none: '', '': `%${at + 1}.` }[kind(format)] })
  }
  // A style is at one level.
  const link = (style: string) => setChanges((all) => all.map((l, i) => (i === at ? { ...l, style } : style && levels[i].style === style ? { ...l, style: '' } : l)))
  const place = (label: string, key: 'numberAt' | 'textAt') => (
    <NumberField label={label} value={(level[key] ?? 0) / TWIPS_PER_INCH} precision={2} step={0.25} min={0} max={22} onCommit={(v) => set({ [key]: Math.round(v * TWIPS_PER_INCH) })} />
  )

  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog style-dialog list-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="list-title"
        onSubmit={(e) => {
          e.preventDefault()
          editor.run({ cmd: 'saveList', draft: { new: !look, levels: changes } })
          onClose()
        }}
      >
        <div className="dialog-text">
          <h2 id="list-title">{look ? 'Edit list' : 'New list'}</h2>
        </div>
        <div className="list-columns">
          <div className="list ed-list" role="group" aria-label="Levels">
            {levels.map((_, i) => (
              <button key={i} type="button" className={`list-item ${i === at ? 'active' : ''}`} aria-pressed={i === at} aria-label={`Level ${i + 1}: ${sample(levels, i) || 'no number'}`} onClick={() => setAt(i)}>
                <span className="label" style={{ paddingLeft: i * 10 }}>
                  {sample(levels, i) || '–'}
                </span>
              </button>
            ))}
          </div>
          <div className="style-fields">
            <SelectField label="Number" value={level.format ?? null} options={FORMATS.some((f) => f.value === level.format) ? FORMATS : [...FORMATS, { value: level.format ?? '', label: 'Other' }]} onChange={setFormat} />
            {bullet ? (
              <TextField label="Bullet" maxLength={10} value={level.text ?? ''} onChange={(e) => set({ text: e.currentTarget.value })} />
            ) : (
              <>
                <div className="grid-2">
                  <TextField label="Before" maxLength={40} value={before} onChange={(e) => write({ before: e.currentTarget.value.replace(/%/g, '') })} />
                  <TextField label="After" maxLength={40} value={after} onChange={(e) => write({ after: e.currentTarget.value.replace(/%/g, '') })} />
                </div>
                <NumberField label="Start at" value={level.start ?? 1} min={0} max={32767} onCommit={(start) => set({ start })} />
                {at > 0 && (
                  <>
                    <Checkbox label="Include the levels above" checked={numbers.length > 2} onChange={(on) => write({ numbers: on ? above(at) : `%${at + 1}` })} />
                    <Checkbox label="Start again after a level above" checked={level.restart !== false} onChange={(restart) => set({ restart })} />
                  </>
                )}
              </>
            )}
            <span className="field-caption">Position, inches</span>
            <div className="grid-2">
              {place('Number', 'numberAt')}
              {place('Text', 'textAt')}
            </div>
            <SelectField label="Align number" value={level.align ?? 'left'} options={SIDES} onChange={(align) => set({ align })} />
            <SelectField label="Between them" value={level.after ?? 'tab'} options={AFTER} onChange={(after) => set({ after })} />
            <SelectField
              label="For style"
              value={level.style ?? ''}
              options={[{ value: '', label: 'None' }, ...sortStyles(styles.filter((s) => !s.character)).map((s) => ({ value: s.styleId, label: s.name }))]}
              onChange={link}
            />
          </div>
        </div>
        <div className="dialog-actions">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit">
            {look ? 'Save' : 'Create'}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
