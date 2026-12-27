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
