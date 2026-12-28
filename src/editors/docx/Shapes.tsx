// The inspector's part for what's drawn in a Word document: how text goes around it, its fill, line and effects, and
// the gallery for new shapes.

import { PenLine, Shapes as ShapesIcon, Type } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { Section, SelectField } from '../../components/ui'
import type { Looks, LooksPatch } from '../../engine/looks'
import type { WordEngine } from '../../engine/word/engine'
import { loadImage } from '../../engine/word/Pages'
import { useDocxEditor, useThemeColors, useWordSelector } from '../../engine/word/react'
import { pickImages } from '../../lib/platform'
import { Act, ActGrid } from '../blocks'
import { EffectFields, FillFields, LineFields } from '../shapes/LookFields'
import { ShapeMenu } from '../shapes/ShapeMenu'
import { LINES, SHAPE_GROUPS } from '../shapes/shapes'
import { useCommands } from './useCommands'

type Wrap = 'inline' | 'square' | 'tight' | 'through' | 'topAndBottom' | 'behind' | 'inFront'

/** What's selected, or the box whose text is being edited (`WordEngine.doc.shapeInfo`). */
interface ShapeInfo {
  kind: 'shape' | 'line' | 'picture' | 'group' | 'other'
  /** Null for one in a group, which goes where the group goes. */
  wrap: Wrap | null
  side: string | null
  preset: string | null
  /** It could have text, and has none. */
  empty: boolean
  looks: Looks
  accent: string
}

const WRAPS: { value: Wrap; label: string }[] = [
  { value: 'inline', label: 'In line with text' },
  { value: 'square', label: 'Square' },
  { value: 'tight', label: 'Tight' },
  { value: 'topAndBottom', label: 'Above and below' },
  { value: 'behind', label: 'Behind text' },
  { value: 'inFront', label: 'In front of text' },
]
const SIDES = [
  { value: 'bothSides', label: 'Both sides' },
  { value: 'left', label: 'Left side' },
  { value: 'right', label: 'Right side' },
  { value: 'largest', label: 'Wider side' },
]
const TITLES = { shape: 'Shape', line: 'Line', picture: 'Picture', group: 'Group', other: 'Object' }

/** Shown while a picture, shape or group is selected, or a box's text is being edited. */
export function ShapeSections() {
  const editor = useDocxEditor()
  const drawn = useWordSelector((e) => !!(e.state.image || e.state.drawing || e.state.textBox), false)
  // What's selected is read by code that comes with the first use.
  const [ready, setReady] = useState(false)
  useEffect(() => {
    if (drawn && !ready) editor?.loadCommands().then(() => setReady(true), () => {})
  }, [drawn, editor, ready])
  return drawn && ready ? <Sections /> : null
}

function Sections() {
  const editor = useDocxEditor()
  const packed = useWordSelector((e) => e.doc.shapeInfo() ?? '', '')
  const info = useMemo(() => (packed ? (JSON.parse(packed) as ShapeInfo) : null), [packed])
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const theme = useThemeColors()
  if (!editor || !info) return null
  const { kind, wrap, side, looks, accent } = info
  const run = (draft: { do: string; [key: string]: unknown }) => void editor.run({ cmd: 'shape', draft })
  const look = (patch: LooksPatch) => run({ do: 'looks', patch })
  // Hands the keyboard back to the document, where the arrows can move it.
  const place = (to: string, side?: string) => (run({ do: 'wrap', to, side }), editor.focus())
  const sided = wrap === 'square' || wrap === 'tight' || wrap === 'through'
  const { effects } = looks
  return (
    <>
      <Section title={editor.state.image ? 'Layout' : TITLES[kind]}>
        {wrap && (
          <SelectField
            label="Text wrapping"
            value={wrap}
            // Word's Through is Tight for all but shapes with holes.
            options={wrap === 'through' ? [...WRAPS, { value: 'through', label: 'Through' }] : WRAPS}
            onChange={(to) => place(to)}
          />
        )}
        {sided && <SelectField label="Text goes on" value={side ?? 'bothSides'} options={SIDES} onChange={(side) => place(wrap, side)} />}
        {kind === 'shape' && (
          <ActGrid fit>
            <Act icon={<PenLine size={15} />} label="Change shape" onMouseDown={(e) => e.preventDefault()} onClick={(e) => setMenu(below(e))} />
            {info.empty && <Act icon={<Type size={15} />} label="Add text" onMouseDown={(e) => e.preventDefault()} onClick={() => (run({ do: 'text' }), editor.focus())} />}
          </ActGrid>
        )}
        {menu && <ShapeMenu anchor={menu} groups={SHAPE_GROUPS} draw={(w, h) => editor.doc.shapeOutlines(w, h) ?? '{}'} onPick={({ preset }) => run({ do: 'change', preset })} onClose={() => setMenu(null)} />}
      </Section>
      {kind !== 'other' && (
        <>
          <Section title={kind === 'shape' || kind === 'group' ? 'Fill & line' : 'Outline'}>
            {(kind === 'shape' || kind === 'group') && <FillFields label="Fill" look={looks.fill} accent={accent} theme={theme} pickPicture={() => pickPicture(editor)} onChange={(fill) => look({ fill })} />}
            <LineFields look={looks.line} ends={kind === 'line'} accent={accent} theme={theme} onChange={(line) => look({ line })} />
          </Section>
          <Section title="Effects" collapsible defaultOpen={!!effects && Object.values(effects).some(Boolean)}>
            <EffectFields look={effects} accent={accent} theme={theme} onChange={(effects) => look({ effects })} />
          </Section>
        </>
      )}
    </>
  )
}

/** Asks for a picture to fill something with, and gives its media id. */
async function pickPicture(editor: WordEngine): Promise<string | null> {
  const [file] = await pickImages({ multiple: false })
  if (!file) return null
  const { bytes, type } = await loadImage(editor, file)
  return editor.disposed ? null : (editor.doc.addPicture(bytes, type) ?? null)
}

const below = (e: React.MouseEvent) => {
  const { left, bottom } = e.currentTarget.getBoundingClientRect()
  return { x: left, y: bottom + 4 }
}

/** The buttons for a new shape and a new text box. */
export function NewShapes({ editor }: { editor: WordEngine | null }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const ready = useCommands('Writan couldn’t add the shape')
  const insert = (draft: { preset?: string; square?: boolean; ends?: [boolean, boolean] }) => {
    editor?.runAndReveal({ cmd: 'shape', draft: { do: 'insert', ...draft } })
    editor?.focus()
  }
  return (
    <>
      <Act
        icon={<ShapesIcon size={15} />}
        label="Shape"
        disabled={!editor}
        onMouseDown={(e) => e.preventDefault()}
        onClick={(e) => {
          const at = below(e)
          ready(() => setMenu(at))
        }}
      />
      <Act icon={<Type size={15} />} label="Text box" disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => ready(() => insert({}))} />
      {menu && editor && (
        <ShapeMenu
          anchor={menu}
          groups={[LINES, ...SHAPE_GROUPS]}
          draw={(w, h) => editor.doc.shapeOutlines(w, h) ?? '{}'}
          onPick={({ preset, ends }, { square }) => insert({ preset, square, ends })}
          onClose={() => setMenu(null)}
        />
      )}
    </>
  )
}
