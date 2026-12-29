// Text whose parts look different, in a cell or a header: which part of it looks how, and changes to that.

export interface TextLook {
  font?: string
  /** In points. */
  size?: number
  bold?: boolean
  italic?: boolean
  underline?: 'single' | 'double'
  strike?: boolean
  vert?: 'super' | 'sub'
  /** Excel's old outline and shadow in a header, which don't show but stay. */
  outline?: boolean
  shadow?: boolean
  /** `#RRGGBB` with the theme's name for it in a cell. In a header, as its code has it: `FF0000`, or a theme's color and how much lighter or darker (`04+034`). */
  color?: string
}
export interface TextRun {
  text: string
  /** Empty for one that looks as the cell or header does. */
  look: TextLook
}

export const sameLook = (a: TextLook, b: TextLook) => (['font', 'size', 'bold', 'italic', 'underline', 'strike', 'vert', 'outline', 'shadow', 'color'] as const).every((k) => (a[k] || undefined) === (b[k] || undefined))

/** Joins neighbours that look the same. */
export const joined = (runs: TextRun[]) =>
  runs.reduce<TextRun[]>((out, run) => {
    const last = out.at(-1)
    if (last && sameLook(last.look, run.look)) last.text += run.text
    else if (run.text) out.push({ ...run })
    return out
  }, [])

export const textOf = (runs: TextRun[]) => runs.map((r) => r.text).join('')

/** The runs of `from..to`, and those before and after it. */
export function split(runs: TextRun[], from: number, to: number): [TextRun[], TextRun[], TextRun[]] {
  const out: [TextRun[], TextRun[], TextRun[]] = [[], [], []]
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

/** How the start of `from..to` looks, or with nothing in it, what's typed there. */
export function lookAt(runs: TextRun[], from: number, to: number): TextLook {
  const [before, inside] = split(runs, from, to)
  return (inside[0] ?? before.at(-1) ?? runs[0])?.look ?? {}
}

/** Changes how `from..to` looks. */
export function restyled(runs: TextRun[], from: number, to: number, change: (look: TextLook) => TextLook): TextRun[] {
  const [before, inside, after] = split(runs, from, to)
  return joined([...before, ...inside.map((r) => ({ ...r, look: change(r.look) })), ...after])
}

/** What of a change to a cell's format is about its letters. Null if some of it is about the cell. */
export function letterPatch(patch: Record<string, unknown>): TextLook | null {
  const out: TextLook = {}
  for (const [k, v] of Object.entries(patch)) {
    if (k === 'underline') out.underline = v ? 'single' : undefined
    else if (k === 'color') out.color = v ? `#${String(v).replace('#', '')}` : undefined
    else if (['bold', 'italic', 'strike', 'font', 'size', 'vert'].includes(k)) Object.assign(out, { [k]: v || undefined })
    else return null
  }
  return out
}

/** The same for a cell, whose own look is `base`: a part that says anything says all of it. */
export const relook = (runs: TextRun[], from: number, to: number, base: TextLook, change: TextLook) =>
  restyled(runs, from, to, (own) => {
    const look = { ...(Object.keys(own).length ? own : base), ...change }
    return sameLook(look, base) ? {} : look
  })

/** The runs with their text changed to `text`: what's new looks as what's before it. */
export function retyped(runs: TextRun[], text: string): TextRun[] {
  const was = textOf(runs)
  let start = 0
  while (start < was.length && start < text.length && was[start] === text[start]) start++
  let end = 0
  while (end < was.length - start && end < text.length - start && was[was.length - 1 - end] === text[text.length - 1 - end]) end++
  const [before, , after] = split(runs, start, was.length - end)
  return joined([...before, { text: text.slice(start, text.length - end), look: lookAt(runs, start, start) }, ...after])
}

/** How a look shows, with its size in pixels and its color as CSS. */
export const lookCss = (look: TextLook, px: string | undefined, color: string | undefined): Record<string, string | number | undefined> => ({
  fontFamily: look.font && `"${look.font}"`,
  fontSize: px,
  fontWeight: look.bold ? 700 : undefined,
  fontStyle: look.italic ? 'italic' : undefined,
  textDecoration: [look.underline && `underline${look.underline === 'double' ? ' double' : ''}`, look.strike && 'line-through'].filter(Boolean).join(' ') || undefined,
  verticalAlign: look.vert,
  color,
})
