// A box to edit text in whose parts look different: a cell's, or a part of a header's.

import { useEffect, useImperativeHandle, useLayoutEffect, useRef } from 'react'
import type React from 'react'
import { joined, lookAt, restyled, sameLook, split, type TextLook, type TextRun } from './runs'

export interface RichTextHandle {
  /** Puts text in place of what's selected. */
  insert: (text: string) => void
  /** Changes how what's selected looks, or all of it when nothing is. */
  format: (change: (look: TextLook) => TextLook) => void
  /** How the start of what's selected looks. */
  look: () => TextLook
}

const same = (a: TextRun[], b: TextRun[]) => a.length === b.length && a.every((r, i) => r.text === b[i].text && sameLook(r.look, b[i].look))

/** How a look shows, with its size in pixels and its color as CSS. */
export const lookCss = (look: TextLook, px: string | undefined, color: string | undefined): React.CSSProperties => ({
  fontFamily: look.font && `"${look.font}"`,
  fontSize: px,
  fontWeight: look.bold ? 700 : undefined,
  fontStyle: look.italic ? 'italic' : undefined,
  textDecoration: [look.underline && `underline${look.underline === 'double' ? ' double' : ''}`, look.strike && 'line-through'].filter(Boolean).join(' ') || undefined,
  verticalAlign: look.vert,
  color,
})

export function RichText({ runs, css, handle, at, onChange, onSelect, onKeyDown, ...rest }: {
  runs: TextRun[]
  css: (look: TextLook) => React.CSSProperties
  handle?: React.Ref<RichTextHandle>
  /** What's selected each time `runs` come from outside, which gives it the keyboard. */
  at?: [number, number] | null
  onChange: (runs: TextRun[], at: [number, number]) => void
  onSelect: (look: TextLook, at: [number, number]) => void
  /** Returns whether it took the key. */
  onKeyDown?: (e: React.KeyboardEvent, insert: (text: string) => void) => boolean
} & Omit<React.HTMLAttributes<HTMLDivElement>, 'onChange' | 'onSelect' | 'onKeyDown'>) {
  const box = useRef<HTMLDivElement>(null)
  const looks = useRef(new WeakMap<Node, TextLook>())
  /** What's shown now, so what comes of typing isn't drawn again under the caret. */
  const shown = useRef<TextRun[] | null>(null)

  const draw = (runs: TextRun[]) => {
    const el = box.current!
    const spans = runs.map(({ text, look }) => {
      const span = document.createElement('span')
      span.textContent = text
      for (const [k, v] of Object.entries(css(look))) if (v) span.style.setProperty(k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), String(v))
      looks.current.set(span, look)
      return span
    })
    // An empty last line shows only with something after it.
    el.replaceChildren(...spans, ...(runs.at(-1)?.text.endsWith('\n') ? [document.createElement('br')] : []))
  }
  const read = (): TextRun[] => {
    const runs: TextRun[] = []
    const walk = (node: Node, look: TextLook) => {
      const own = looks.current.get(node) ?? look
      if (node.nodeType === Node.TEXT_NODE) runs.push({ text: node.textContent!.replace(/\u00a0/g, ' '), look: own })
      node.childNodes.forEach((n) => walk(n, own))
    }
    walk(box.current!, {})
    return joined(runs)
  }
  /** Where the selection is in the text, if it's here. */
  const selected = (): [number, number] | null => {
    const s = getSelection()
    if (!s?.rangeCount || !box.current?.contains(s.anchorNode)) return null
    const r = s.getRangeAt(0)
    const before = document.createRange()
    before.selectNodeContents(box.current)
    before.setEnd(r.startContainer, r.startOffset)
    const from = before.toString().length
    return [from, from + r.toString().length]
  }
  const select = (from: number, to: number) => {
    const point = (at: number): [Node, number] => {
      let left = at
      for (const span of box.current!.childNodes) {
        const text = span.firstChild
        if (!text || text.nodeType !== Node.TEXT_NODE) continue
        if (left <= text.textContent!.length) return [text, left]
        left -= text.textContent!.length
      }
      return [box.current!, box.current!.childNodes.length]
    }
    const range = document.createRange()
    range.setStart(...point(from))
    range.setEnd(...point(to))
    const s = getSelection()!
    s.removeAllRanges()
    s.addRange(range)
  }
  const last = useRef<[number, number]>([0, 0])
  const change = (runs: TextRun[], from: number, to: number) => {
    shown.current = runs
    draw(runs)
    box.current!.focus({ preventScroll: true })
    select(from, to)
    last.current = [from, to]
    onChange(runs, last.current)
    onSelect(lookAt(runs, from, to), last.current)
  }
  const insert = (text: string) => {
    const runs = read()
    const [from, to] = selected() ?? last.current
    const [before, , after] = split(runs, from, to)
    change(joined([...before, { text, look: lookAt(runs, from, to) }, ...after]), from + text.length, from + text.length)
  }

  useLayoutEffect(() => {
    if (shown.current && same(runs, shown.current)) return
    shown.current = runs
    draw(runs)
    if (!at) return
    last.current = at
    box.current!.focus({ preventScroll: true })
    select(...at)
  })
  useImperativeHandle(handle, () => ({
    insert,
    format: (look) => {
      const runs = read()
      const at = selected() ?? last.current
      const [from, to] = at[0] === at[1] ? [0, Infinity] : at
      change(restyled(runs, from, to, look), at[0], at[1])
    },
    look: () => lookAt(read(), ...(selected() ?? last.current)),
  }))
  const noted = () => {
    const at = selected()
    if (!at) return
    last.current = at
    onSelect(lookAt(read(), ...at), at)
  }
  const onNoted = useRef(noted)
  onNoted.current = noted
  // A drag can end outside.
  useEffect(() => {
    const on = () => onNoted.current()
    document.addEventListener('selectionchange', on)
    // How it looks and its lines are changed here. An Enter pressed in a field that gives this the keyboard would
    // land here too.
    const own = (e: InputEvent) => (e.inputType.startsWith('format') || e.inputType === 'insertParagraph') && e.preventDefault()
    const el = box.current!
    el.addEventListener('beforeinput', own)
    return () => {
      document.removeEventListener('selectionchange', on)
      el.removeEventListener('beforeinput', own)
    }
  }, [])
  return (
    <div
      {...rest}
      ref={box}
      role="textbox"
      aria-multiline="true"
      contentEditable
      suppressContentEditableWarning
      onFocus={noted}
      onKeyUp={noted}
      onInput={(e) => {
        const runs = read()
        if (!runs.length && !(e.nativeEvent as InputEvent).isComposing) box.current!.replaceChildren()
        shown.current = runs
        onChange(runs, selected() ?? last.current)
        noted()
      }}
      onKeyDown={(e) => {
        // The browser says so a little after the key that selected it.
        noted()
        if (onKeyDown?.(e, insert) || e.key !== 'Enter' || e.nativeEvent.isComposing || e.keyCode === 229) return
        e.preventDefault()
        insert('\n')
      }}
      onPaste={(e) => {
        e.preventDefault()
        insert(e.clipboardData.getData('text/plain').replace(/\r\n?/g, '\n'))
      }}
    />
  )
}
