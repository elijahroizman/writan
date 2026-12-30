// Lightweight Insert buttons for shapes and text boxes; the full shape gallery and inspector
// fields live in `./Shapes` and load on first click or selection.

import { Shapes as ShapesIcon, Type } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'
import type { WordEngine } from '../../engine/word/engine'
import { Act } from '../blocks'
import { useCommands } from './useCommands'

const InsertShapeMenu = lazy(() => import('./Shapes').then((m) => ({ default: m.InsertShapeMenu })))

const below = (e: React.MouseEvent) => {
  const { left, bottom } = e.currentTarget.getBoundingClientRect()
  return { x: left, y: bottom + 4 }
}

const insertInto = (editor: WordEngine | null) => (draft: { preset?: string; square?: boolean; ends?: [boolean, boolean] }) => {
  editor?.runAndReveal({ cmd: 'shape', draft: { do: 'insert', ...draft } })
  editor?.focus()
}

export function NewTextBox({ editor }: { editor: WordEngine | null }) {
  const ready = useCommands('Writan couldn’t add the text box')
  return <Act icon={<Type size={15} />} label="Text box" disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => ready(() => insertInto(editor)({}))} />
}

export function NewShape({ editor }: { editor: WordEngine | null }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const ready = useCommands('Writan couldn’t add the shape')
  const insert = insertInto(editor)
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
      {menu && editor && (
        <Suspense fallback={null}>
          <InsertShapeMenu anchor={menu} editor={editor} onPick={insert} onClose={() => setMenu(null)} />
        </Suspense>
      )}
    </>
  )
}
