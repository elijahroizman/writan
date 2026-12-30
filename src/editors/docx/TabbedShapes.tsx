// The controls of a picture or shape for TabbedInspector.tsx.

import { PenLine, Type } from 'lucide-react'
import { useEffect, useMemo, useState } from 'react'
import { Section, SelectField } from '../../components/ui'
import type { LooksPatch } from '../../engine/looks'
import { useDocxEditor, useThemeColors, useWordSelector } from '../../engine/word/react'
import { Act, ActGrid, FormatPainter } from '../blocks'
import { EffectFields, FillFields, LineFields } from '../shapes/LookFields'
import { ShapeMenu } from '../shapes/ShapeMenu'
import { SHAPE_GROUPS } from '../shapes/shapes'
import { below, pickPicture, type ShapeInfo, SIDES, TITLES, WRAPS } from './Shapes'

/** Shown while a picture, shape or group is selected, or a box's text is being edited. With `effects`, just those, which are a block of their own. */
export function ShapeSections({ effects }: { effects?: boolean }) {
  const editor = useDocxEditor()
  const drawn = useWordSelector((e) => !!(e.state.image || e.state.drawing || e.state.textBox), false)
  // What's selected is read by code that comes with the first use.
  const [ready, setReady] = useState(false)
  useEffect(() => {
    if (drawn && !ready) editor?.loadCommands().then(() => setReady(true), () => {})
  }, [drawn, editor, ready])
  return drawn && ready ? <Sections only={effects} /> : null
}

function Sections({ only }: { only?: boolean }) {
  const editor = useDocxEditor()
  const packed = useWordSelector((e) => e.shapeInfoRaw(), '')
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
  if (only)
    return kind === 'other' ? null : (
      <Section title="Effects">
        <EffectFields look={effects} accent={accent} theme={theme} onChange={(effects) => look({ effects })} />
      </Section>
    )
  return (
    <>
      <Section title={editor.state.image ? 'Layout' : TITLES[kind]} actions={<FormatPainter engine={editor} />}>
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
        <Section title={kind === 'shape' || kind === 'group' ? 'Fill & line' : 'Outline'}>
          {(kind === 'shape' || kind === 'group') && <FillFields label="Fill" look={looks.fill} accent={accent} theme={theme} pickPicture={() => pickPicture(editor)} onChange={(fill) => look({ fill })} />}
          <LineFields look={looks.line} ends={kind === 'line'} accent={accent} theme={theme} onChange={(line) => look({ line })} />
        </Section>
      )}
    </>
  )
}
