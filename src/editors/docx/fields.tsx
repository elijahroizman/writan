// The fields for how paragraphs and letters are spaced, which the inspector and the style dialog share.

import { NumberField, SelectField } from '../../components/ui'
import type { ParaIndents } from '../../engine/word/engine'

export const TWIPS_PER_INCH = 1440
export const TWIPS_PER_POINT = 20
export const HALF_INCH = TWIPS_PER_INCH / 2

/** Indents in inches and spacing in points, as in Word's Paragraph dialog. */
export function IndentFields({ value, set, onEnter: back }: { value: ParaIndents | null; set: (set: Partial<ParaIndents>) => void; onEnter?: () => void }) {
  const enabled = !!value
  const first = value?.firstLine ?? null
  const kind = first === null ? null : first > 0 ? 'first' : first < 0 ? 'hanging' : 'none'
  const side = (label: string, key: 'left' | 'right') => {
    const at = value?.[key] ?? null
    return (
      <NumberField
        label={label}
        value={at === null ? null : at / TWIPS_PER_INCH}
        precision={2}
        step={0.25}
        min={-22}
        max={22}
        disabled={!enabled}
        onCommit={(v) => set({ [key]: Math.round(v * TWIPS_PER_INCH) })}
        onEnter={back}
      />
    )
  }
  const space = (label: string, key: 'before' | 'after') => {
    const at = value?.[key] ?? null
    return (
      <NumberField
        label={label}
        value={at === null ? null : at / TWIPS_PER_POINT}
        precision={1}
        step={2}
        min={0}
        max={1584}
        disabled={!enabled}
        onCommit={(v) => set({ [key]: Math.round(v * TWIPS_PER_POINT) })}
        onEnter={back}
      />
    )
  }
  return (
    <>
      <span className="field-caption">Indents, inches</span>
      <div className="grid-2">
        {side('Left', 'left')}
        {side('Right', 'right')}
      </div>
      <div className="ed-font-row">
        <SelectField
          label="Special"
          value={kind}
          placeholder="Mixed"
          disabled={!enabled}
          options={[
            { value: 'none', label: 'None' },
            { value: 'first', label: 'First line' },
            { value: 'hanging', label: 'Hanging' },
          ]}
          onChange={(k) => {
            const by = Math.abs(first ?? 0) || HALF_INCH
            if (k) set({ firstLine: k === 'none' ? 0 : k === 'first' ? by : -by })
          }}
          onPicked={back}
        />
        <NumberField
          label={<span className="sr-label">Special indent by</span>}
          value={first ? Math.abs(first) / TWIPS_PER_INCH : null}
          precision={2}
          step={0.25}
          min={0}
          max={22}
          disabled={!enabled || !first}
          onCommit={(v) => set({ firstLine: Math.round(v * TWIPS_PER_INCH) * (kind === 'hanging' ? -1 : 1) })}
          onEnter={back}
        />
      </div>
      <span className="field-caption">Space around paragraphs, points</span>
      <div className="grid-2">
        {space('Before', 'before')}
        {space('After', 'after')}
      </div>
    </>
  )
}

/** The space between letters, in points. */
export function LetterSpacing({ value, onCommit, onEnter, disabled }: { value: number | null; onCommit: (twips: number) => void; onEnter?: () => void; disabled?: boolean }) {
  return (
    <NumberField
      label="Letter spacing"
      suffix="pt"
      value={value === null ? null : value / TWIPS_PER_POINT}
      precision={2}
      step={0.5}
      min={-1584}
      max={1584}
      disabled={disabled}
      onCommit={(v) => onCommit(Math.round(v * TWIPS_PER_POINT))}
      onEnter={onEnter}
    />
  )
}
