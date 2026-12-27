import { Baseline, Bold, Italic, PaintBucket, Strikethrough, Underline } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { IconButton, NumberField, SelectField, Switch } from '../../components/ui'
import type { CellComment, CellCommentOp, NoteFormat } from '../../engine/sheets/engine'
import { noteFill, noteRuns } from '../../engine/sheets/noteLook'
import { BlockRow, ColorButton, Tools } from '../blocks'
import { FONTS } from './fonts'

/** Where in `el`'s text a place in the page is, or null when it's not in it. */
function offsetIn(el: Element, node: Node | null, offset: number): number | null {
  if (!node || !el.contains(node)) return null
  const before = document.createRange()
  before.setStart(el, 0)
  before.setEnd(node, offset)
  return before.toString().length
}

/** The place in the page of a character of `el`'s text. */
function placeIn(el: Element, at: number): [Node, number] {
  const texts = document.createTreeWalker(el, NodeFilter.SHOW_TEXT)
  let left = at
  for (let node = texts.nextNode(); node; node = texts.nextNode()) {
    const { length } = node as Text
    if (left <= length) return [node, left]
    left -= length
  }
  return [el, el.childNodes.length]
}

/** How the picked cell's note looks: the words selected in its card, or else all of it, and its box. */
export function NoteTools({ note, run }: { note: CellComment; run: (op: CellCommentOp) => void }) {
  const box = useRef<HTMLDivElement>(null)
  const range = useRef<[number, number] | null>(null)
  const [, setPicked] = useState('')
  const textOf = () => box.current?.closest('.comment')?.querySelector('.comment-text')
  useEffect(() => {
    // A color or font picker takes the selection away, so it's kept until something else in the note is picked.
    const keep = () => {
      const s = document.getSelection()
      const el = textOf()
      const ends = s && el && [offsetIn(el, s.anchorNode, s.anchorOffset), offsetIn(el, s.focusNode, s.focusOffset)]
      if (!ends || ends[0] === null || ends[1] === null) return
      range.current = ends[0] === ends[1] ? null : [Math.min(ends[0], ends[1]), Math.max(ends[0], ends[1])]
      setPicked(String(range.current))
    }
    document.addEventListener('selectionchange', keep)
    return () => document.removeEventListener('selectionchange', keep)
  }, [])
  // The words stay selected as their parts of the page change.
  const again = useRef(false)
  useLayoutEffect(() => {
    const el = textOf()
    if (!again.current || !range.current || !el) return
    again.current = false
    const [from, to] = range.current.map((at) => placeIn(el, at))
    document.getSelection()?.setBaseAndExtent(...from, ...to)
  })
  const format = (look: NoteFormat) => {
    again.current = true
    run({ do: 'format', on: note.id, range: range.current ?? undefined, look })
  }
  // What the first of the words, or of the note, looks like.
  const look = (): NoteFormat => {
    let left = range.current?.[0] ?? 0
    const runs = noteRuns(note, false)
    return runs.find((r) => (left -= r.text.length) < 0) ?? runs[0] ?? {}
  }
  const flip = (key: 'bold' | 'italic' | 'underline' | 'strike') => () => format({ [key]: !look()[key] })
  const first = look()
  const font = first.font ?? 'Tahoma'
  return (
    <div className="note-tools" ref={box} onClick={(e) => e.stopPropagation()}>
      <div className="ed-font-row">
        <SelectField value={font} options={[...new Set([font, 'Tahoma', ...FONTS])].map((f) => ({ value: f, label: f }))} onChange={(f) => format({ font: f })} />
        <NumberField label={<span className="sr-label">Note font size</span>} value={first.size ?? 9} precision={1} step={1} min={1} max={409} onCommit={(size) => format({ size })} />
      </div>
      {/* The words stay selected when a button is pressed. */}
      <div onMouseDown={(e) => (e.target as Element).closest('button') && e.preventDefault()}>
        <Tools label="Note text">
          <IconButton label="Bold note text" active={first.bold} onClick={flip('bold')}>
            <Bold size={15} />
          </IconButton>
          <IconButton label="Italic note text" active={first.italic} onClick={flip('italic')}>
            <Italic size={15} />
          </IconButton>
          <IconButton label="Underline note text" active={first.underline} onClick={flip('underline')}>
            <Underline size={15} />
          </IconButton>
          <IconButton label="Strike through note text" active={first.strike} onClick={flip('strike')}>
            <Strikethrough size={15} />
          </IconButton>
          <ColorButton value={first.color ?? null} label="Note text color" icon={<Baseline size={15} />} onChange={(color) => format({ color })} />
          <ColorButton value={noteFill(note)} label="Note color" icon={<PaintBucket size={15} />} onChange={(color) => run({ do: 'fill', on: note.id, color })} />
        </Tools>
      </div>
      <BlockRow end={<Switch label="Always show" checked={!!note.look?.shown} onChange={(shown) => run({ do: 'show', on: note.id, shown })} />}>Always show</BlockRow>
    </div>
  )
}
