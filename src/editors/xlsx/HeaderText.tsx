// A part of a header or footer as someone edits it: text with its fonts, sizes and colors, and `&[Page]` for
// what's filled in on each page.

import { useRef } from 'react'
import type React from 'react'
import { codesOf, runsOf } from '../../engine/sheets/headerCodes'
import type { TextLook, TextRun } from '../../engine/sheets/runs'
import { lookCss, RichText, type RichTextHandle } from '../../engine/sheets/RichText'

export function HeaderText({ codes, normal, label, placeholder, handle, onChange, onSelect }: {
  codes: string
  /** The size of the workbook's normal text, in points. */
  normal: number
  label: string
  placeholder: string
  handle: React.Ref<RichTextHandle>
  onChange: (codes: string) => void
  onSelect: (look: TextLook) => void
}) {
  /** What the codes say, which for those that come of typing is what was typed. */
  const said = useRef<{ codes: string; runs: TextRun[] } | null>(null)
  if (said.current?.codes !== codes) said.current = { codes, runs: runsOf(codes) }
  return (
    <RichText
      className="header-text"
      aria-label={label}
      data-placeholder={placeholder}
      spellCheck={false}
      handle={handle}
      runs={said.current.runs}
      css={(look) => lookCss(look, look.size ? `${Math.min(22, Math.max(9, (look.size / normal) * 13))}px` : undefined, look.color?.length === 6 && /^[0-9a-f]+$/i.test(look.color) ? `#${look.color}` : undefined)}
      onChange={(runs) => {
        said.current = { codes: codesOf(runs, normal), runs }
        onChange(said.current.codes)
      }}
      onSelect={onSelect}
    />
  )
}
