// Excel's codes in headers and footers (`&LBudget&RPage &P`) as someone edits them: three texts, with
// `&[Page]` for what's filled in on each page, as Excel's own dialog shows them. How the text looks is
// in the codes too, and stays with it.

/** What a header can fill in: its name in Excel's dialog, and its code. */
export const HEADER_FIELDS = [
  { name: 'Page', code: 'P', label: 'Page number' },
  { name: 'Pages', code: 'N', label: 'Number of pages' },
  { name: 'Date', code: 'D', label: 'Date' },
  { name: 'Time', code: 'T', label: 'Time' },
  { name: 'File', code: 'F', label: 'File name' },
  { name: 'Path', code: 'Z', label: 'Folder' },
  { name: 'Tab', code: 'A', label: 'Sheet name' },
] as const
/** One Writan shows and keeps, but can't add. */
const PICTURE = { name: 'Picture', code: 'G' }

export type Sections = [left: string, center: string, right: string]

/** The next code in `codes` at `i`, with its text (`&"Arial,Bold"`, `&14`), or one character. */
function next(codes: string, i: number): string {
  if (codes[i] !== '&' || i + 1 >= codes.length) return codes[i]
  const rest = codes.slice(i)
  return /^&(?:"[^"]*"|K(?:[0-9A-F]{6}|\d\d[+-]\d{3})|\d{1,3}|[^])/i.exec(rest)![0]
}

/** Which of the three texts each code is in, left as it's written. What comes first is in the middle. */
export function sectionsOf(codes: string): Sections {
  const out: Sections = ['', '', '']
  let at = 1
  for (let i = 0; i < codes.length; ) {
    const piece = next(codes, i)
    i += piece.length
    const place = piece.length === 2 && piece[0] === '&' ? 'LCR'.indexOf(piece[1].toUpperCase()) : -1
    if (place >= 0) at = place
    else out[at] += piece
  }
  return out
}

export const joinSections = (s: Sections) => s.map((text, i) => (text ? `&${'LCR'[i]}${text}` : '')).join('')

const isFormat = (piece: string) => piece.length > 1 && !/^&[&PNDTFZAG]$/i.test(piece)

/** A section as someone reads it, without how it looks. */
export function sectionText(section: string): string {
  let out = ''
  for (let i = 0; i < section.length; ) {
    const piece = next(section, i)
    i += piece.length
    if (piece.length < 2) out += piece
    else if (piece === '&&') out += '&'
    else if (!isFormat(piece)) out += `&[${[...HEADER_FIELDS, PICTURE].find((f) => f.code === piece[1].toUpperCase())!.name}]`
  }
  return out
}

/** `section` with its text changed to `text`: it looks as it did at the start all the way through. */
export function withText(section: string, text: string): string {
  if (sectionText(section) === text) return section
  let lead = ''
  for (let i = 0; i < section.length; ) {
    const piece = next(section, i)
    if (!isFormat(piece)) break
    lead += piece
    i += piece.length
  }
  const codes = text.replace(/&\[(\w+)\]|&/g, (all, name: string | undefined) => {
    const field = [...HEADER_FIELDS, PICTURE].find((f) => f.name.toLowerCase() === name?.toLowerCase())
    return field ? `&${field.code}` : `&&${all.slice(1)}`
  })
  // A number right after a size would be part of it.
  return text && lead + (/&\d+$/.test(lead) && /^\d/.test(codes) ? ' ' : '') + codes
}

/** How some of a header's text looks. What isn't there is as the workbook's normal text. */
export interface HeaderLook {
  font?: string
  /** In points. */
  size?: number
  bold?: boolean
  italic?: boolean
  underline?: 'single' | 'double'
  strike?: boolean
  vert?: 'super' | 'sub'
  /** Excel's old outline and shadow, which don't show but stay. */
  outline?: boolean
  shadow?: boolean
  /** As the code has it: `FF0000`, or a theme's color and how much lighter or darker (`04+034`). */
  color?: string
}
export interface HeaderRun {
  /** With `&[Page]` for what's filled in. */
  text: string
  look: HeaderLook
}

export const sameLook = (a: HeaderLook, b: HeaderLook) => (['font', 'size', 'bold', 'italic', 'underline', 'strike', 'vert', 'outline', 'shadow', 'color'] as const).every((k) => (a[k] || undefined) === (b[k] || undefined))

/** A section's text with how each part looks. */
export function runsOf(section: string): HeaderRun[] {
  const runs: HeaderRun[] = []
  let look: HeaderLook = {}
  for (let i = 0; i < section.length; ) {
    const piece = next(section, i)
    i += piece.length
    if (!isFormat(piece)) {
      const text = sectionText(piece)
      const last = runs.at(-1)
      if (last && sameLook(last.look, look)) last.text += text
      else if (text) runs.push({ text, look })
      continue
    }
    const code = piece[1].toUpperCase()
    const toggle = <T,>(now: T | undefined, to: T) => (now === to ? undefined : to)
    if (code === '"') {
      const [font, style = ''] = piece.slice(2, -1).split(',')
      look = { ...look, font: /^-?$/.test(font.trim()) ? undefined : font.trim(), bold: /bold/i.test(style), italic: /italic|oblique/i.test(style) }
    } else if (/\d/.test(code)) look = { ...look, size: Number(piece.slice(1)) || undefined }
    else if (code === 'K') look = { ...look, color: piece.length > 2 ? piece.slice(2).toUpperCase() : look.color }
    else if (code === 'B') look = { ...look, bold: !look.bold }
    else if (code === 'I') look = { ...look, italic: !look.italic }
    else if (code === 'U' || code === 'E') look = { ...look, underline: toggle(look.underline, code === 'U' ? 'single' : 'double') }
    else if (code === 'S') look = { ...look, strike: !look.strike }
    else if (code === 'O') look = { ...look, outline: !look.outline }
    else if (code === 'H') look = { ...look, shadow: !look.shadow }
    else if (code === 'X' || code === 'Y') look = { ...look, vert: toggle(look.vert, code === 'X' ? 'super' : 'sub') }
  }
  return runs
}

/** The codes for text that looks so. `normal` is the size of the workbook's normal text. */
export function codesOf(runs: HeaderRun[], normal: number): string {
  let out = ''
  let now: HeaderLook = {}
  for (const { text, look } of runs) {
    if (!text) continue
    if (now.underline !== look.underline && now.underline) out += now.underline === 'single' ? '&U' : '&E'
    if (now.vert !== look.vert && now.vert) out += now.vert === 'super' ? '&X' : '&Y'
    if (now.underline !== look.underline && look.underline) out += look.underline === 'single' ? '&U' : '&E'
    if (now.vert !== look.vert && look.vert) out += look.vert === 'super' ? '&X' : '&Y'
    if (!now.strike !== !look.strike) out += '&S'
    if (!now.outline !== !look.outline) out += '&O'
    if (!now.shadow !== !look.shadow) out += '&H'
    if (now.color !== look.color) out += `&K${look.color ?? '01+000'}`
    const sized = now.size !== look.size
    if (sized) out += `&${Math.round(look.size ?? normal)}`
    // A number right after a size would be part of it, so the font comes between.
    if (now.font !== look.font || !now.bold !== !look.bold || !now.italic !== !look.italic || (sized && /^\d/.test(text))) {
      out += `&"${look.font ?? '-'},${[look.bold && 'Bold', look.italic && 'Italic'].filter(Boolean).join(' ') || 'Regular'}"`
    }
    out += withText('', text) || ''
    now = look
  }
  return out
}
