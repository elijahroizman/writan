// The inspector for the selected pictures and shapes on a sheet.

import { Copy, Crop, FlipHorizontal2, FlipVertical2, Group, Shapes, Trash2, Ungroup } from 'lucide-react'
import { useState } from 'react'
import { AltTextSection } from '../AltText'
import { Act, ActGrid, InspectorBlocks } from '../blocks'
import { IconButton, NumberField, Section, SelectField } from '../../components/ui'
import type { ShapeMoves, ShapeOp, ShapesView, ShapeTextLook } from '../../engine/sheets/shapes'
import type { LooksPatch } from '../../engine/looks'
import type { ThemeColors } from '../../lib/themeColors'
import { LayerButtons } from '../shapes/LayerButtons'
import { EffectFields, FillFields, LineFields } from '../shapes/LookFields'
import { ShapeMenu } from '../shapes/ShapeMenu'
import { LINES, SHAPE_GROUPS } from '../shapes/shapes'
import { TextFields } from '../shapes/TextFields'
import { FONTS } from './fonts'

const NAMES = { picture: 'Picture', shape: 'Shape', textBox: 'Text box', line: 'Line', group: 'Group', other: 'Object' }
const MOVES: { value: ShapeMoves; label: string }[] = [
  { value: 'withCells', label: 'Move and size' },
  { value: 'butKeepsSize', label: 'Only move' },
  { value: 'not', label: 'Stay in place' },
]

const PIXELS_PER_INCH = 96

export default function ShapePanel({ view, theme, onChange, onCrop, onDelete, onDuplicate, onGroup, draw, pickPicture }: {
  view: ShapesView
  theme: ThemeColors
  onChange: (op: ShapeOp) => void
  onCrop: () => void
  onDelete: () => void
  onDuplicate: () => void
  onGroup: (how: 'group' | 'ungroup') => void
  /** The engine's outlines of the shapes one can be. */
  draw: (width: number, height: number) => string
  /** Asks for a picture to fill something with, and gives its media id. */
  pickPicture: () => Promise<string | null>
}) {
  const { shapes, looks, accent } = view
  const ids = shapes.map((s) => s.id)
  const one = shapes.length === 1 ? shapes[0] : null
  const set = (patch: LooksPatch) => onChange({ shape: 'set', ids, patch: { looks: patch } })
  const place = (to: { w?: number; h?: number; rot?: number }) => {
    if (!one) return
    let { w, h } = { w: one.w, h: one.h, ...to }
    // A picture keeps its proportions, as dragging its corners does.
    if (one.is === 'picture' && one.w > 0 && one.h > 0) {
      if (to.w !== undefined) h = (one.h * w) / one.w
      else if (to.h !== undefined) w = (one.w * h) / one.h
    }
    onChange({ shape: 'place', places: [{ id: one.id, x: one.x, y: one.y, w, h, rot: to.rot ?? one.rot }] })
  }
  const flip = (horizontal: boolean) => onChange({ shape: 'flip', ids, horizontal })
  const moves = shapes.every((s) => s.moves === shapes[0].moves) ? shapes[0].moves : ''
  const lines = shapes.every((s) => s.is === 'line')
  const { fill, line, effects } = looks
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const changeable = lines || shapes.every((s) => s.is === 'shape' || s.is === 'textBox' || s.is === 'picture')
  const written = shapes.filter((s) => s.textLook && (s.is !== 'group' || s.text)).map((s) => s.id)
  const text = shapes.find((s) => s.id === written[0])?.textLook ?? ({} as Partial<ShapeTextLook>)
  const shown = (
    <>
      <Section
        title={one ? NAMES[one.is] : `${shapes.length} objects`}
        actions={
          <IconButton label="Delete" size="sm" onClick={onDelete}>
            <Trash2 size={14} />
          </IconButton>
        }
      >
        {one && (
          <div className="grid-2">
            <NumberField label="W" suffix="in" value={one.w / PIXELS_PER_INCH} precision={2} step={0.1} min={0} onCommit={(w) => place({ w: w * PIXELS_PER_INCH })} />
            <NumberField label="H" suffix="in" value={one.h / PIXELS_PER_INCH} precision={2} step={0.1} min={0} onCommit={(h) => place({ h: h * PIXELS_PER_INCH })} />
            {one.is !== 'other' && (
              <>
                <NumberField label="∠" value={one.rot} suffix="°" onCommit={(rot) => place({ rot: ((rot % 360) + 360) % 360 })} />
                <div className="block-tools">
                  <IconButton label="Flip horizontally" onClick={() => flip(true)}>
                    <FlipHorizontal2 size={15} />
                  </IconButton>
                  <IconButton label="Flip vertically" onClick={() => flip(false)}>
                    <FlipVertical2 size={15} />
                  </IconButton>
                </div>
              </>
            )}
          </div>
        )}
        <SelectField label="With cells" value={moves} options={moves ? MOVES : [{ value: '', label: 'Mixed' }, ...MOVES]} onChange={(to) => to && onChange({ shape: 'set', ids, patch: { moves: to as ShapeMoves } })} />
        <LayerButtons onArrange={(how) => onChange({ shape: 'restack', ids, how })} canArrange={(how) => view.restack.includes(how)}>
          <Act icon={<Copy size={15} />} label="Duplicate" onClick={onDuplicate} />
          {changeable && (
            <Act
              icon={<Shapes size={15} />}
              label="Change shape"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                setMenu({ x: r.left, y: r.bottom + 4 })
              }}
            />
          )}
        </LayerButtons>
        {(shapes.length > 1 || shapes.some((s) => s.is === 'group') || one?.is === 'picture') && (
          <ActGrid>
            {shapes.length > 1 && <Act icon={<Group size={15} />} label="Group" onClick={() => onGroup('group')} />}
            {shapes.some((s) => s.is === 'group') && <Act icon={<Ungroup size={15} />} label="Ungroup" onClick={() => onGroup('ungroup')} />}
            {one?.is === 'picture' && (
              <Act icon={<Crop size={15} />} label="Crop" disabled={!one.media} title={one.media ? 'Crop' : 'A rotated or flipped picture can’t be cropped here'} onClick={onCrop} />
            )}
          </ActGrid>
        )}
        {menu && <ShapeMenu anchor={menu} groups={lines ? [LINES] : SHAPE_GROUPS} draw={draw} onPick={({ preset }) => onChange({ shape: 'preset', ids, preset })} onClose={() => setMenu(null)} />}
      </Section>
    </>
  )
  const effectFields = effects && (
    <Section title="Effects">
      <EffectFields look={effects} accent={accent} theme={theme} onChange={(effects) => set({ effects })} />
    </Section>
  )
  return (
    <InspectorBlocks
      kind="xlsx"
      names={{ shape: one ? NAMES[one.is] : 'Objects' }}
      blocks={{
        shape: shown,
        'shape-text': written.length > 0 && (
          <Section title="Text">
            <TextFields look={text} theme={theme} fonts={FONTS} onChange={(patch) => onChange({ shape: 'text', ids: written, patch: patch as Partial<ShapeTextLook> })} />
          </Section>
        ),
        fill: (fill || line) && (
          <Section title={lines ? 'Line' : 'Fill & line'}>
            {!lines && <FillFields label="Fill" look={fill} accent={accent} theme={theme} pickPicture={pickPicture} onChange={(fill) => set({ fill })} />}
            <LineFields look={line} ends={shapes.some((s) => s.ends)} accent={accent} theme={theme} onChange={(line) => set({ line })} />
          </Section>
        ),
        effects: effectFields,
        [one?.is === 'picture' ? 'alt-text' : 'alt-shape']: one && <AltTextSection key={one.id} alt={one.alt} onChange={(alt) => onChange({ shape: 'set', ids, patch: { alt } })} />,
      }}
    />
  )
}
