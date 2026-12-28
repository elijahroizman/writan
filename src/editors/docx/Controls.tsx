// The inspector's part for a content control: filling it in, and what it's like. The button for a new one is in the
// Insert section.

import { ImagePlus, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { Button, Checkbox, PopoverMenu, Section, SelectField, TextArea, TextField } from '../../components/ui'
import { dayFormats, formatDay } from '../../engine/word/dates'
import type { ControlInfo, ControlKind, WordEngine } from '../../engine/word/engine'
import { useDocxEditor, useWordSelector } from '../../engine/word/react'
import { shrinkPicture } from '../../lib/pictures'
import { pickImages, showError } from '../../lib/platform'
import { useTyped } from '../AltText'
import { CONTROLS } from './controlKinds'

const today = () => new Date().toLocaleDateString('sv')

/** Shown while the caret is in a content control. */
export default function ControlSections() {
  const editor = useDocxEditor()
  // What it's like is read by code that comes with the first use.
  const [ready, setReady] = useState(!!editor?.commandsHere)
  useEffect(() => {
    if (!ready) editor?.loadCommands().then(() => setReady(true), () => {})
  }, [editor, ready])
  const packed = useWordSelector((e) => (ready ? (e.doc.controls(false) ?? '') : ''), '')
  const info = useMemo(() => (packed ? (JSON.parse(packed) as ControlInfo) : null), [packed])
  // (What's typed in the fields of one isn't for the next.)
  return editor && info ? <Fields key={info.key} editor={editor} info={info} /> : null
}

function Fields({ editor, info }: { editor: WordEngine; info: ControlInfo }) {
  const { key, kind } = info
  const run = (draft: { do: string; [key: string]: unknown }) => void editor.run({ cmd: 'control', draft: { key, ...draft } })
  const set = (set: Partial<ControlInfo>) => run({ do: 'change', set })
  const title = useTyped(info.title, (title) => set({ title }))
  const placeholder = useTyped(info.placeholder, (placeholder) => set({ placeholder }))
  const choices = useTyped(info.choices.join('\n'), (text) => set({ choices: text.split('\n') }))
  const list = kind === 'dropDown' || kind === 'comboBox'
  const lang = info.lang || navigator.language
  const formats = [...new Set([...(info.format ? [info.format] : []), ...dayFormats(lang)])]
  const reformat = (format: string) => {
    editor.run({ cmd: 'beginGroup' })
    set({ format })
    if (info.date) run({ do: 'date', date: info.date, text: formatDay(info.date, format, lang) })
    editor.run({ cmd: 'endGroup' })
  }
  return (
    <Section title={kind === 'other' ? 'Content control' : CONTROLS[kind]}>
      {kind === 'checkBox' && <Checkbox label="Checked" checked={info.checked} disabled={info.noEdit} onChange={(on) => run({ do: 'check', on })} />}
      {list && (
        <SelectField
          label="Choice"
          value={info.empty ? null : info.text}
          placeholder="None"
          disabled={info.noEdit}
          options={[...info.choices.map((c) => ({ value: c, label: c })), ...(info.empty ? [] : [{ value: '', label: 'None' }])]}
          onChange={(text) => run(text ? { do: 'choose', text } : { do: 'clear' })}
          onPicked={() => editor.focus()}
        />
      )}
      {kind === 'date' && <DayField day={info.date} disabled={info.noEdit} onChange={(date) => run(date ? { do: 'date', date, text: formatDay(date, info.format || formats[0], lang) } : { do: 'clear' })} />}
      {kind === 'picture' && (
        <Button disabled={info.noEdit} onClick={() => void choosePicture(editor, key)}>
          <ImagePlus size={14} /> Choose a picture
        </Button>
      )}
      <TextField label="Title" maxLength={64} {...title} />
      {kind !== 'checkBox' && kind !== 'picture' && kind !== 'other' && <TextField label="Placeholder" maxLength={255} {...placeholder} />}
      {list && (
        <>
          <span className="field-caption">Choices, one on each line</span>
          <TextArea aria-label="Choices, one on each line" {...choices} rows={Math.min(8, Math.max(3, info.choices.length + 1))} />
        </>
      )}
      {kind === 'date' && <SelectField label="Format" value={info.format || formats[0]} options={formats.map((f) => ({ value: f, label: formatDay(info.date || today(), f, lang) }))} onChange={reformat} />}
      <Checkbox label="Can’t be deleted" checked={info.noDelete} onChange={(noDelete) => set({ noDelete })} />
      <Checkbox label="Contents can’t be edited" checked={info.noEdit} onChange={(noEdit) => set({ noEdit })} />
      <Button variant="danger" disabled={info.noDelete} onMouseDown={(e) => e.preventDefault()} onClick={() => (run({ do: 'remove' }), editor.focus())}>
        <Trash2 size={14} /> Remove control
      </Button>
    </Section>
  )
}

/** A year typed a digit at a time isn't a day yet, so it counts from 1000 on. */
function DayField({ day, disabled, onChange }: { day: string; disabled: boolean; onChange: (day: string) => void }) {
  const [draft, setDraft] = useState(day)
  useEffect(() => setDraft(day), [day])
  return (
    <TextField
      label="Date"
      type="date"
      max="9999-12-31"
      data-control-day=""
      value={draft}
      disabled={disabled}
      onChange={(e) => {
        const next = e.currentTarget.value
        setDraft(next)
        if (next >= '1000') onChange(next)
      }}
      onBlur={() => !draft && day && onChange('')}
    />
  )
}

async function choosePicture(editor: WordEngine, key: string) {
  const [file] = await pickImages()
  if (!file) return
  const picture = await shrinkPicture(new Uint8Array(await file.arrayBuffer()), file.type, 1600, 1600)
  if (editor.disposed) return
  if (!picture || !editor.fillPicture(key, picture.bytes, picture.type, picture.width, picture.height)) void showError('Try another file.', 'Writan couldn’t put that picture in')
  editor.focus()
}

/** The choices of the list the caret is in, under it on the page. */
export function ControlChoices({ editor, anchor, onClose }: { editor: WordEngine; anchor: { x: number; y: number }; onClose: () => void }) {
  const [info] = useState(() => JSON.parse(editor.doc.controls(false) ?? 'null') as ControlInfo | null)
  if (!info) return null
  const run = (draft: object) => {
    editor.run({ cmd: 'control', draft: { key: info.key, ...draft } })
    editor.focus()
  }
  return (
    <PopoverMenu
      anchor={anchor}
      onClose={onClose}
      opener={editor.input}
      items={[
        ...info.choices.map((text) => ({ label: text, onSelect: () => run({ do: 'choose', text }) })),
        { label: 'None', separatorBefore: true, disabled: info.empty, onSelect: () => run({ do: 'clear' }) },
      ]}
    />
  )
}

/** A quiet picture of a picture, for a control that hasn't got one yet. */
async function blankPicture(): Promise<Uint8Array> {
  const size = 240
  const canvas = document.createElement('canvas')
  canvas.width = canvas.height = size
  const c = canvas.getContext('2d')!
  c.fillStyle = '#eef1f5'
  c.fillRect(0, 0, size, size)
  c.strokeStyle = c.fillStyle = '#9aa5b4'
  c.lineWidth = 6
  c.lineJoin = 'round'
  c.strokeRect(60, 75, 120, 90)
  c.beginPath()
  c.arc(90, 104, 9, 0, 7)
  c.fill()
  c.beginPath()
  c.moveTo(66, 156)
  c.lineTo(108, 126)
  c.lineTo(126, 140)
  c.lineTo(150, 114)
  c.lineTo(174, 140)
  c.stroke()
  const blob = await new Promise<Blob | null>((done) => canvas.toBlob(done, 'image/png'))
  return new Uint8Array(await blob!.arrayBuffer())
}

/** Puts a new control in at the caret, or around the selected text. */
export async function insertControl(editor: WordEngine, kind: ControlKind) {
  const picture = kind === 'picture' ? await blankPicture() : null
  if (editor.disposed) return
  editor.run({ cmd: 'beginGroup' })
  editor.runAndReveal({ cmd: 'control', draft: { do: 'insert', kind, text: navigator.language, set: { format: dayFormats(navigator.language)[0] } } })
  if (picture) editor.fillPicture(undefined, picture, 'image/png', 120, 120)
  editor.run({ cmd: 'endGroup' })
  editor.focus()
}
