// The dialog that changes how a list numbers its levels, or makes a list that does it another way.

import '../../components/share.css'
import { Bold, Italic, Plus, SquareDashed } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Button, Checkbox, IconButton, Modal, NumberField, SelectField, TextField } from '../../components/ui'
import type { LevelDraft, ListLook, StyleOption, WordEngine } from '../../engine/word/engine'
import { useFontFamily, useThemeColors } from '../../engine/word/react'
import { pickImages, showError } from '../../lib/platform'
import { shrinkPicture } from '../../lib/pictures'
import { ColorDots, TEXT_COLORS, Tools } from '../blocks'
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

/** Room for a picture that's a bullet on a sharp screen, in big text. */
const PICTURE = 256

/** A picture that's a bullet: its id, and the document's name for it, or itself when it's not in the document yet. */
type Bullet = [id: string, media: string | { bytes: Uint8Array; type: string }]

/** One of them, as small as a bullet. */
function BulletPicture({ editor, media }: { editor: WordEngine; media: Bullet[1] | undefined }) {
  const [src, setSrc] = useState<string>()
  useEffect(() => {
    const picture = typeof media === 'string' ? { bytes: editor.doc.media(media), type: editor.doc.mediaType(media) ?? 'image/png' } : media
    if (!picture?.bytes) return setSrc(undefined)
    const url = URL.createObjectURL(new Blob([picture.bytes as Uint8Array<ArrayBuffer>], { type: picture.type }))
    setSrc(url)
    return () => URL.revokeObjectURL(url)
  }, [editor, media])
  return src ? <img className="ed-bullet-picture" src={src} alt="" /> : null
}

/** Asks for the number the list goes on from here with. */
export function NumberDialog({ editor, onClose }: { editor: WordEngine; onClose: () => void }) {
  const [at, setAt] = useState(() => (JSON.parse(editor.doc.listLook() ?? 'null') as ListLook | null)?.number ?? 1)
  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="number-title"
        onSubmit={(e) => {
          e.preventDefault()
          editor.run({ cmd: 'restartList', at })
          onClose()
        }}
      >
        <div className="dialog-text">
          <h2 id="number-title">Set number</h2>
        </div>
        <TextField label="Number" autoFocus type="number" min={0} max={32767} value={at} onFocus={(e) => e.currentTarget.select()} onChange={(e) => setAt(Math.min(32767, Math.max(0, Math.trunc(Number(e.currentTarget.value)))))} />
        <div className="dialog-actions">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit">
            Set
          </Button>
        </div>
      </form>
    </Modal>
  )
}

export function ListDialog({ editor, styles, onClose }: { editor: WordEngine; styles: StyleOption[]; onClose: () => void }) {
  const [look] = useState(() => JSON.parse(editor.doc.listLook() ?? 'null') as ListLook | null)
  const [at, setAt] = useState(look?.level ?? 0)
  const [name, setName] = useState(look?.style?.[1] ?? '')
  const [taken, setTaken] = useState(false)
  const [pictures, setPictures] = useState<Bullet[]>(look?.pictures ?? [])
  const fonts = useFontFamily().options
  const theme = useThemeColors()
  // Only what's changed goes back, so what the dialog doesn't show of a level stays.
  const [changes, setChanges] = useState<LevelDraft[]>(() => (look ? look.levels.map(() => ({})) : PRESETS[0].levels))
  const levels = changes.map((c, i) => ({ ...look?.levels[i], ...c }))
  const level = levels[at]
  const { before, numbers, after } = parts(level.text ?? '')
  const bullet = level.format === 'bullet'
  const media = (id: string | undefined) => pictures.find(([p]) => p === id)?.[1]

  const set = (by: LevelDraft) => setChanges((all) => all.map((l, i) => (i === at ? { ...l, ...by } : l)))
  const write = (by: Partial<ReturnType<typeof parts>>) => {
    // What's written on a level that has no label yet goes around its number.
    const to = { before, numbers: numbers || (level.text || level.format === 'none' ? '' : `%${at + 1}`), after, ...by }
    set({ text: to.before + to.numbers + to.after })
  }
  const choosePicture = async () => {
    const [file] = await pickImages()
    if (!file) return
    const picture = await shrinkPicture(new Uint8Array(await file.arrayBuffer()), file.type, PICTURE, PICTURE)
    if (!picture) return void showError('Try another file.', 'That picture can’t be a bullet')
    // It goes in the document with the rest.
    const id = `new ${pictures.length}`
    setPictures((all) => [...all, [id, picture]])
    set({ format: 'bullet', picture: id })
  }
  const save = () => {
    const chosen = changes.map((l) => media(l.picture)).map((m) => (typeof m === 'object' ? m : null))
    const levels = changes.map((l, i) => (chosen[i] ? { ...l, picture: undefined } : l))
    const named = name.trim() !== (look?.style?.[1] ?? '')
    editor.run({ cmd: 'beginGroup' })
    const saved = editor.run<boolean>({ cmd: 'saveList', draft: { new: !look, levels, ...(named ? { name } : {}) } })
    // New pictures go in the document only once the name is a good one, since they stay there.
    if (saved && chosen.some(Boolean)) editor.run({ cmd: 'saveList', draft: { levels: chosen.map((p) => (p ? { picture: editor.doc.addBulletPicture(p.bytes, p.type) } : {})) } })
    editor.run({ cmd: 'endGroup' })
    return saved
  }
  const setFormat = (format: string) => {
    if (format === 'picture') return void (pictures.length ? set({ format: 'bullet', picture: pictures[0][0] }) : choosePicture())
    if (level.picture) return set({ format, picture: '', legal: false, text: format === 'bullet' ? '•' : format === 'none' ? '' : `%${at + 1}.` })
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
          if (!save()) return setTaken(true)
          onClose()
        }}
      >
        <div className="dialog-text">
          <h2 id="list-title">{look ? 'Edit list' : 'New list'}</h2>
        </div>
        <div className="list-columns">
          <div className="list ed-list" role="group" aria-label="Levels">
            {levels.map((l, i) => (
              <button key={i} type="button" className={`list-item ${i === at ? 'active' : ''}`} aria-pressed={i === at} aria-label={`Level ${i + 1}: ${sample(levels, i) || 'no number'}`} onClick={() => setAt(i)}>
                <span className="label" style={{ paddingLeft: i * 10 }}>
                  {media(l.picture) ? <BulletPicture editor={editor} media={media(l.picture)} /> : sample(levels, i) || '–'}
                </span>
              </button>
            ))}
          </div>
          <div className="style-fields">
            <SelectField
              label="Number"
              value={level.picture ? 'picture' : (level.format ?? null)}
              options={[...FORMATS, { value: 'picture', label: 'Picture' }, ...(FORMATS.some((f) => f.value === level.format) ? [] : [{ value: level.format ?? '', label: 'Other' }])]}
              onChange={setFormat}
            />
            {level.picture ? (
              <Tools label="Picture">
                {pictures.map(([id, media], i) => (
                  <IconButton key={id} label={`Picture ${i + 1}`} active={id === level.picture} onClick={() => set({ picture: id })}>
                    <BulletPicture editor={editor} media={media} />
                  </IconButton>
                ))}
                <IconButton label="Choose a picture" onClick={() => void choosePicture()}>
                  <Plus size={15} />
                </IconButton>
              </Tools>
            ) : bullet ? (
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
            <div className="ed-font-row">
              {!bullet && <SelectField value={level.font ?? ''} options={[{ value: '', label: 'Text’s font' }, ...[...new Set([...fonts, ...(level.font ? [level.font] : [])])].map((f) => ({ value: f, label: f }))]} onChange={(font) => set({ font })} />}
              <NumberField label={bullet ? 'Size' : <span className="sr-label">Size</span>} value={level.size ? level.size / 2 : null} precision={1} min={1} max={400} onCommit={(v) => set({ size: Math.round(v * 2) })} />
            </div>
            {!level.picture && (
              <>
                <Tools label="Number style">
                  <IconButton label="Bold" active={!!level.bold} onClick={() => set({ bold: !level.bold })}>
                    <Bold size={15} />
                  </IconButton>
                  <IconButton label="Italic" active={!!level.italic} onClick={() => set({ italic: !level.italic })}>
                    <Italic size={15} />
                  </IconButton>
                </Tools>
                <ColorDots label="Number color" value={level.color || null} colors={TEXT_COLORS} theme={theme} onChange={(color) => set({ color })}>
                  <IconButton label="Text’s color" size="sm" disabled={!level.color} onClick={() => set({ color: '' })}>
                    <SquareDashed size={14} />
                  </IconButton>
                </ColorDots>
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
            <TextField label="Name as a list style" maxLength={253} value={name} onChange={(e) => (setName(e.currentTarget.value), setTaken(false))} />
            {taken && (
              <p className="share-error" role="alert">
                {/[,;{}\\]/.test(name) ? 'Give it a name without commas, semicolons, braces or backslashes.' : 'Another style has that name.'}
              </p>
            )}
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
