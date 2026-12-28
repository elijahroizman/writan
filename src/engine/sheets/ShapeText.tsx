// Writing in a shape's or text box's text on a sheet. The engine lays it out and changes it, as on a slide.

import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { isMac } from '../../lib/platform'
import { useCaretBlink } from '../caretBlink'
import { textKey } from '../textKeys'
import type { SheetsEngine } from './engine'
import type { TextAct, Writing } from './shapes'

type Point = [x: number, y: number]

export interface ShapeWriting {
  id: number
  /** Where it was double-clicked, or null for all of its text. */
  at: Point | null
  /** What was typed to start it. */
  typed?: string
}

export function ShapeText({ engine, sheet, writing, z, pointAt, onEnd }: { engine: SheetsEngine; sheet: number; writing: ShapeWriting; z: number; pointAt: (e: { clientX: number; clientY: number }) => Point; onEnd: () => void }) {
  const [now, setNow] = useState<Writing | null>(null)
  const latest = useRef(now)
  const input = useRef<HTMLTextAreaElement>(null)
  const caret = useRef<HTMLDivElement>(null)
  const composing = useRef(false)
  const end = useRef(onEnd)
  end.current = onEnd
  const act = (does: TextAct) => {
    const held = latest.current?.held
    if (!held) return
    const next = engine.writeInShape(sheet, held, does)
    if (!next) return end.current()
    latest.current = next
    setNow(next)
  }
  const acts = useRef(act)
  acts.current = act

  useLayoutEffect(() => {
    const first = engine.writeInShape(sheet, { id: writing.id, anchor: [[0], 0], focus: [[0], 0] }, { cmd: 'beginEdit', at: writing.at })
    if (!first) return end.current()
    latest.current = first
    setNow(first)
    if (writing.typed) acts.current({ cmd: 'insertText', text: writing.typed })
    input.current?.focus({ preventScroll: true })
  }, [engine, sheet, writing])

  // Undo, or someone else, changed it: the caret goes where its text is now.
  const revision = engine.gridRevision
  const seen = useRef(revision)
  useEffect(() => {
    if (seen.current !== revision && engine.wroteAt !== revision) acts.current({ cmd: 'look' })
    seen.current = revision
  }, [engine, revision])

  // Typed text never enters the field (see SlideCanvas).
  useEffect(() => {
    const el = input.current
    if (!el) return
    const onBeforeInput = (e: InputEvent) => {
      if (e.inputType === 'historyUndo' || e.inputType === 'historyRedo') {
        e.preventDefault()
        engine.run({ cmd: e.inputType === 'historyUndo' ? 'undo' : 'redo' })
        return
      }
      if (composing.current || e.isComposing || (e.inputType !== 'insertText' && e.inputType !== 'insertReplacementText')) return
      e.preventDefault()
      const text = e.data ?? e.dataTransfer?.getData('text/plain') ?? ''
      if (text) acts.current({ cmd: 'insertText', text })
    }
    el.addEventListener('beforeinput', onBeforeInput)
    return () => el.removeEventListener('beforeinput', onBeforeInput)
  }, [engine])

  const overlay = now?.overlay ?? null
  const blink = useCaretBlink(caret, input, overlay)
  useEffect(() => engine.subscribe(blink), [engine, blink])

  const onDown = (e: React.MouseEvent) => {
    e.stopPropagation()
    if (e.button !== 0) return
    e.preventDefault()
    input.current?.focus({ preventScroll: true })
    const [x, y] = pointAt(e)
    act({ cmd: 'textClick', x, y, extend: e.shiftKey, count: Math.min(3, e.detail) })
    const move = (e: MouseEvent) => {
      const [x, y] = pointAt(e)
      acts.current({ cmd: 'textDrag', x, y })
    }
    const up = () => {
      window.removeEventListener('mousemove', move)
      window.removeEventListener('mouseup', up)
    }
    window.addEventListener('mousemove', move)
    window.addEventListener('mouseup', up)
  }

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (composing.current || e.nativeEvent.isComposing) return
    const mod = isMac ? e.metaKey : e.ctrlKey
    const does = textKey(e)
    const mark = ({ b: 'bold', i: 'italic', u: 'underline' } as const)[e.key.toLowerCase()]
    if (does?.cmd === 'endEdit') end.current()
    else if (does) act(does)
    else if (mod && !e.altKey && e.key.toLowerCase() === 'z') engine.run({ cmd: e.shiftKey ? 'redo' : 'undo' })
    else if (mod && !e.altKey && mark) act({ cmd: 'textStyle', patch: { [mark]: !engine.shapesView([writing.id], sheet)?.shapes[0]?.textLook?.[mark] } })
    else {
      // The rest is typed, or the app's.
      if (!mod) e.stopPropagation()
      return
    }
    e.preventDefault()
    e.stopPropagation()
  }
  const onCopy = (e: React.ClipboardEvent, cut: boolean) => {
    e.stopPropagation()
    e.preventDefault()
    if (!now?.copied) return
    e.clipboardData.setData('text/plain', now.copied)
    if (cut) act({ cmd: 'backspace', word: false })
  }
  const onPaste = (e: React.ClipboardEvent) => {
    e.stopPropagation()
    e.preventDefault()
    const text = e.clipboardData.getData('text/plain')
    if (text) act({ cmd: 'insertText', text: text.replace(/\r\n?/g, '\n') })
  }

  const at = overlay?.caret
  return (
    <div className="sg-writing" style={{ insetInlineStart: (overlay?.x ?? 0) * z, top: (overlay?.y ?? 0) * z, width: (overlay?.w ?? 0) * z, height: (overlay?.h ?? 0) * z, rotate: `${overlay?.rot ?? 0}deg` }} onMouseDown={onDown}>
      <div dir="ltr" className="sg-writing-marks">
        {overlay?.rects.map((r, i) => <div key={i} className="sg-text-sel" style={{ left: r[0] * z, top: r[1] * z, width: r[2] * z, height: r[3] * z }} />)}
        {at && <div ref={caret} className="sg-text-caret" style={{ left: at[0] * z, top: at[1] * z, height: at[2] * z }} />}
        <textarea
          ref={input}
          className="sg-text-input"
          aria-label="Shape text"
          style={at ? { left: at[0] * z, top: at[1] * z, height: at[2] * z } : undefined}
          onKeyDown={onKeyDown}
          onCopy={(e) => onCopy(e, false)}
          onCut={(e) => onCopy(e, true)}
          onPaste={onPaste}
          onCompositionStart={() => (composing.current = true)}
          onCompositionEnd={(e) => {
            composing.current = false
            e.currentTarget.value = ''
            if (e.data) act({ cmd: 'insertText', text: e.data })
          }}
        />
      </div>
    </div>
  )
}
