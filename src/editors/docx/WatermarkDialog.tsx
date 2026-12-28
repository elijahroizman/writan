// The dialog for the words or picture behind the text of every page.

import '../../components/share.css'
import { ImagePlus } from 'lucide-react'
import { useState } from 'react'
import { Button, Checkbox, Modal, NumberField, Segmented, SelectField, TextField } from '../../components/ui'
import type { Watermark, WordEngine } from '../../engine/word/engine'
import { useFontFamily, usePageSetup } from '../../engine/word/react'
import { shrinkPicture } from '../../lib/pictures'
import { pickImages, showError } from '../../lib/platform'
import { ColorDots, TEXT_COLORS } from '../blocks'

/** What Word offers to put there. */
const WORDS = ['CONFIDENTIAL', 'DO NOT COPY', 'DRAFT', 'SAMPLE', 'URGENT', 'ASAP', 'COPY', 'ORIGINAL', 'PERSONAL', 'TOP SECRET']
const COLORS = [{ hex: 'C0C0C0', name: 'Light gray' }, ...TEXT_COLORS]
/** Sharp enough behind text, in pixels to a point. */
const PICTURE_DETAIL = 2

export function WatermarkDialog({ editor, onClose }: { editor: WordEngine; onClose: () => void }) {
  const [there] = useState(() => JSON.parse(editor.doc.watermark() ?? 'null') as Watermark | null)
  const [kind, setKind] = useState<'text' | 'picture'>(there?.picture ? 'picture' : 'text')
  const fonts = useFontFamily().options
  const { pageSetup } = usePageSetup()
  const [words, setWords] = useState<Omit<Watermark, 'picture' | 'scale' | 'washout'>>(() => (there && !there.picture ? there : { text: WORDS[0], font: 'Calibri', size: null, color: 'C0C0C0', diagonal: true, faded: true }))
  const [other, setOther] = useState(!WORDS.includes(words.text))
  const [picture, setPicture] = useState<Pick<Watermark, 'picture' | 'scale' | 'washout'>>(() => (there?.picture ? there : { picture: null, scale: null, washout: true }))
  const [chosen, setChosen] = useState<{ name: string; bytes: Uint8Array; type: string } | null>(null)
  const set = (by: Partial<typeof words>) => setWords({ ...words, ...by })
  const ready = kind === 'text' ? !!words.text.trim() : !!(chosen ?? picture.picture)

  const choose = async () => {
    const [file] = await pickImages()
    if (!file) return
    const page = ((pageSetup?.pageHeightTwips ?? 15840) / 20) * PICTURE_DETAIL
    const small = await shrinkPicture(new Uint8Array(await file.arrayBuffer()), file.type, page, page)
    if (!small) return void showError('Try another file.', 'That picture can’t be a watermark')
    setChosen({ name: file.name, ...small })
  }
  const save = (mark: object | null) => {
    editor.run({ cmd: 'layout', draft: { change: 'watermark', mark } })
    onClose()
  }

  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog style-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="watermark-title"
        onSubmit={(e) => {
          e.preventDefault()
          if (!ready) return
          if (kind === 'text') return save({ ...words, picture: null })
          const part = chosen ? editor.doc.addWatermarkPicture(chosen.bytes, chosen.type) : picture.picture
          if (!part) return void showError('Try another file.', 'That picture can’t be a watermark')
          save({ picture: part, scale: picture.scale, washout: picture.washout })
        }}
      >
        <div className="dialog-text">
          <h2 id="watermark-title">Watermark</h2>
        </div>
        <div className="style-fields">
          <Segmented
            value={kind}
            onChange={setKind}
            options={[
              { value: 'text', label: 'Text' },
              { value: 'picture', label: 'Picture' },
            ]}
          />
          {kind === 'text' ? (
            <>
              <SelectField
                label="Words"
                value={other ? 'other' : words.text}
                options={[...WORDS.map((w) => ({ value: w, label: w })), { value: 'other', label: 'Other' }]}
                onChange={(v) => (setOther(v === 'other'), v !== 'other' && set({ text: v }))}
              />
              {other && <TextField aria-label="Watermark text" autoFocus maxLength={200} value={words.text} onFocus={(e) => e.currentTarget.select()} onChange={(e) => set({ text: e.currentTarget.value })} />}
              <SelectField label="Font" value={words.font} options={[...new Set([...fonts, words.font])].map((f) => ({ value: f, label: f }))} onChange={(font) => set({ font })} />
              {words.size !== null && <NumberField label="Size" suffix="pt" value={words.size} min={8} max={400} onCommit={(size) => set({ size })} />}
              <ColorDots label="Color" value={words.color} colors={COLORS} onChange={(color) => set({ color })} />
              <Segmented
                value={words.diagonal ? 'diagonal' : 'horizontal'}
                onChange={(v) => set({ diagonal: v === 'diagonal' })}
                options={[
                  { value: 'diagonal', label: 'Diagonal' },
                  { value: 'horizontal', label: 'Horizontal' },
                ]}
              />
              <Checkbox label="Fit to the page" checked={words.size === null} onChange={(fit) => set({ size: fit ? null : 72 })} />
              <Checkbox label="Semitransparent" checked={words.faded} onChange={(faded) => set({ faded })} />
            </>
          ) : (
            <>
              <Button onClick={() => void choose()}>
                <ImagePlus size={14} /> {chosen?.name ?? (picture.picture ? 'Change picture' : 'Choose a picture')}
              </Button>
              {picture.scale !== null && <NumberField label="Size" suffix="%" value={picture.scale} min={1} max={1000} onCommit={(scale) => setPicture({ ...picture, scale })} />}
              <Checkbox label="Fit to the page" checked={picture.scale === null} onChange={(fit) => setPicture({ ...picture, scale: fit ? null : 100 })} />
              <Checkbox label="Washout" checked={picture.washout} onChange={(washout) => setPicture({ ...picture, washout })} />
            </>
          )}
        </div>
        <div className="dialog-actions">
          {there && (
            <Button variant="danger" onClick={() => save(null)}>
              Remove
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={!ready}>
            {there ? 'Save' : 'Add'}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
