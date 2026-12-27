// A part of a header or footer as someone edits it: text with its fonts, sizes and colors, and `&[Page]` for
// what's filled in on each page.

import { useImperativeHandle, useLayoutEffect, useRef } from 'react'
import type React from 'react'
import { codesOf, runsOf, sameLook, type HeaderLook, type HeaderRun } from '../../engine/sheets/headerCodes'

export interface HeaderTextHandle {
  /** Puts text in place of what's selected. */
  insert: (text: string) => void
  /** Changes how what's selected looks, or all of it when nothing is. */
  format: (change: (look: HeaderLook) => HeaderLook) => void
  /** How the start of what's selected looks. */
  look: () => HeaderLook
}

const css = (look: HeaderLook, normal: number): React.CSSProperties => ({
  fontFamily: look.font && `"${look.font}"`,
  fontSize: look.size && `${Math.min(22, Math.max(9, (look.size / normal) * 13))}px`,
  fontWeight: look.bold ? 700 : undefined,
  fontStyle: look.italic ? 'italic' : undefined,
  textDecoration: [look.underline && `underline${look.underline === 'double' ? ' double' : ''}`, look.strike && 'line-through'].filter(Boolean).join(' ') || undefined,
  verticalAlign: look.vert,
  color: look.color?.length === 6 && /^[0-9a-f]+$/i.test(look.color) ? `#${look.color}` : undefined,
})

/** Joins neighbours that look the same. */
const joined = (runs: HeaderRun[]) =>
  runs.reduce<HeaderRun[]>((out, run) => {
    const last = out.at(-1)
    if (last && sameLook(last.look, run.look)) last.text += run.text
    else if (run.text) out.push({ ...run })
    return out
  }, [])

/** The runs of `from..to`, and those before and after it. */
function split(runs: HeaderRun[], from: number, to: number): [HeaderRun[], HeaderRun[], HeaderRun[]] {
  const out: [HeaderRun[], HeaderRun[], HeaderRun[]] = [[], [], []]
  let at = 0
  for (const { text, look } of runs) {
    for (const [i, [a, b]] of ([[0, from], [from, to], [to, Infinity]] as const).entries()) {
      const part = text.slice(Math.max(0, a - at), Math.max(0, b - at))
      if (part) out[i].push({ text: part, look })
    }
    at += text.length
  }
  return out
}

export function HeaderText({ codes, normal, label, placeholder, handle, onChange, onSelect }: {
  codes: string
  /** The size of the workbook's normal text, in points. */
  normal: number
  label: string
  placeholder: string
  handle: React.Ref<HeaderTextHandle>
  onChange: (codes: string) => void
  onSelect: (look: HeaderLook) => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const looks = useRef(new WeakMap<Node, HeaderLook>())
  /** What's shown now, so what comes of typing isn't drawn again under the caret. */
  const shown = useRef<string | null>(null)

  const draw = (runs: HeaderRun[]) => {
    const el = box.current!
    const spans = runs.map(({ text, look }) => {
      const span = document.createElement('span')
      span.textContent = text
      for (const [k, v] of Object.entries(css(look, normal))) if (v) span.style.setProperty(k.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`), String(v))
      looks.current.set(span, look)
      return span
    })
    // An empty last line shows only with something after it.
    el.replaceChildren(...spans, ...(runs.at(-1)?.text.endsWith('\n') ? [document.createElement('br')] : []))
  }
  const read = (): HeaderRun[] => {
    const runs: HeaderRun[] = []
    const walk = (node: Node, look: HeaderLook) => {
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
  const lookAt = (runs: HeaderRun[], [from, to]: [number, number]): HeaderLook => {
    const [before, inside] = split(runs, from, to)
    return (inside[0] ?? before.at(-1) ?? runs[0])?.look ?? {}
  }
  const send = (runs: HeaderRun[]) => {
    shown.current = codesOf(runs, normal)
    onChange(shown.current)
  }
  const change = (runs: HeaderRun[], from: number, to: number) => {
    const all = joined(runs)
    draw(all)
    box.current!.focus()
    select(from, to)
    last.current = [from, to]
    send(all)
    onSelect(lookAt(all, [from, to]))
  }
  const insert = (text: string) => {
    const runs = read()
    const [from, to] = selected() ?? last.current
    const [before, , after] = split(runs, from, to)
    change([...before, { text, look: lookAt(runs, [from, to]) }, ...after], from + text.length, from + text.length)
  }

  useLayoutEffect(() => {
    if (codes === shown.current) return
    shown.current = codes
    draw(runsOf(codes))
  })
  useImperativeHandle(handle, () => ({
    insert,
    format: (look) => {
      const runs = read()
      const at = selected() ?? last.current
      const length = runs.reduce((n, r) => n + r.text.length, 0)
      const [from, to] = at[0] === at[1] ? [0, length] : at
      const [before, inside, after] = split(runs, from, to)
      change([...before, ...inside.map((r) => ({ ...r, look: look(r.look) })), ...after], at[0], at[1])
    },
    look: () => lookAt(read(), selected() ?? last.current),
  }))
  const noted = () => {
    const at = selected()
    if (!at) return
    last.current = at
    onSelect(lookAt(read(), at))
  }
  return (
    <div
      ref={box}
      className="header-text"
      role="textbox"
      aria-multiline="true"
      aria-label={label}
      data-placeholder={placeholder}
      contentEditable
      suppressContentEditableWarning
      spellCheck={false}
      onFocus={noted}
      onKeyUp={noted}
      onMouseUp={noted}
      onInput={() => {
        const runs = read()
        if (!runs.length) box.current!.replaceChildren()
        send(runs)
        noted()
      }}
      onKeyDown={(e) => {
        if (e.key !== 'Enter') return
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
