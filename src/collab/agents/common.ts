// What every kind of document's tools share: the errors an agent can act on, reading
// arguments, and what a tool answers with.

import type { AltText } from '../../engine/alt'
import { themeColor, type ThemeColors } from '../../lib/themeColors'

export class ToolError extends Error {}

/** For a document the person keeps agents out of (state/keptOut.ts). */
export const KEPT_OUT = 'Your person doesn’t let agents into this document.'

export type Args = Record<string, unknown>

/** A picture in an answer, for MCP's image content. */
export interface Picture {
  /** Base64. */
  data: string
  mimeType: string
}

/**
 * What a tool answers. `after`, when there is one, runs once the change has reached the others,
 * so what it says is the shared document's state: an edit says what it changed.
 */
export interface Answer {
  text: string
  pictures?: Picture[]
  after?: () => string | Promise<string>
}

export interface Tool {
  name: string
  description: string
  inputSchema: Record<string, unknown>
}

export const doc = { type: 'string', description: 'From list_documents.' }

/** A Word paragraph, by number or id. */
export const paraRef = (what: string) => ({ type: ['integer', 'string'], description: `${what}. A number, or an id like "#k3f9x2".` })

/** What a picture, shape or chart is described as. */
export const ALT = {
  alt_text: { type: 'string', description: 'Describes it to someone who can’t see it. "" removes it.' },
  decorative: { type: 'boolean', description: 'Only decoration, so it has no alt text.' },
}

/** The alt text `ALT`'s arguments ask for, or undefined if they don't. `now` is what it has, when it can have any. */
export function altArg(args: Args, now: AltText | undefined): AltText | undefined {
  const text = str(args, 'alt_text')
  const decorative = bool(args, 'decorative')
  if (text === undefined && decorative === undefined) return undefined
  if (!now) throw new ToolError('That can’t have alt text: it’s an equation, or linked to a workbook.')
  if (decorative && text?.trim()) throw new ToolError('Something decorative has no alt text. Give alt_text or decorative.')
  return { text: decorative ? '' : (text ?? now.text), decorative: decorative ?? false }
}

/** How the tools say what alt text something has. */
export const altNow = (alt: AltText | undefined) => (alt?.decorative ? 'decorative' : alt?.text ? `alt text “${alt.text}”` : '')

/** Where a shape goes on a slide. */
export const BOX = {
  x: { type: 'number', description: 'The left edge in pixels, 96 to an inch.' },
  y: { type: 'number', description: 'The top edge in pixels.' },
  width: { type: 'number', description: 'In pixels.' },
  height: { type: 'number', description: 'In pixels.' },
}

/** How text looks, in Word and PowerPoint. */
export const TEXT_FORMAT = {
  font: { type: 'string', description: 'Like "Georgia".' },
  size: { type: 'number', description: 'In points.' },
  bold: { type: 'boolean' },
  italic: { type: 'boolean' },
  underline: { type: 'boolean' },
  strikethrough: { type: 'boolean' },
  color: { type: 'string', description: 'Like "#1F4E79", or in Word and PowerPoint the theme’s, like "accent1", "accent1+40" (40% lighter) or "tx1".' },
  align: { type: 'string', enum: ['left', 'center', 'right', 'justify'] },
}

/** In a paragraph's text for a mark that nothing shows, such as a bookmark's or a field's, so every place stays where it is. */
export const MARK = '\uFFF9'

/** Where words are in a paragraph's text, whatever marks are between them. */
export function wordsIn(text: string, words: string, matchCase = false): [from: number, to: number][] {
  const at: number[] = []
  for (let i = 0; i < text.length; i++) if (text[i] !== MARK) at.push(i)
  const plain = (t: string) => (matchCase ? t : t.toLowerCase())
  const [hay, needle] = [plain(at.map((i) => text[i]).join('')), plain(words)]
  const out: [number, number][] = []
  // (A letter that has more of them in lower case would shift the rest.)
  if (hay.length !== at.length) return out
  for (let i = hay.indexOf(needle); i >= 0 && needle; i = hay.indexOf(needle, i + needle.length)) out.push([at[i], at[i + needle.length - 1] + 1])
  return out
}

/** Word's highlight colors. */
export const HIGHLIGHTS = ['yellow', 'green', 'cyan', 'magenta', 'blue', 'red', 'darkBlue', 'darkCyan', 'darkGreen', 'darkMagenta', 'darkRed', 'darkYellow', 'darkGray', 'lightGray', 'black', 'none']

export const str = (a: Args, k: string) => (typeof a[k] === 'string' ? (a[k] as string) : undefined)
export const num = (a: Args, k: string) => {
  const v = a[k]
  if (typeof v === 'number' && Number.isFinite(v)) return v
  // Some clients send numbers as strings.
  if (typeof v === 'string' && v.trim() && Number.isFinite(Number(v))) return Number(v)
  return undefined
}
export const int = (a: Args, k: string) => {
  const v = num(a, k)
  return v === undefined ? undefined : Math.trunc(v)
}
export const bool = (a: Args, k: string) => {
  const v = a[k]
  if (typeof v === 'boolean') return v
  if (v === 'true') return true
  if (v === 'false') return false
  return undefined
}

export function need<T>(v: T | undefined, what: string): T {
  if (v === undefined) throw new ToolError(`Give ${what}.`)
  return v
}

/**
 * What `work` gives, once the document is checked to be still open. A document closed meanwhile
 * is what the agent hears about, even when `work` failed, since the failure may come from the close.
 */
export async function whileOpen<T>(e: { disposed: boolean }, work: Promise<T>): Promise<T> {
  let value: T
  try {
    value = await work
  } catch (err) {
    if (e.disposed) throw new ToolError('The document closed.')
    throw err
  }
  if (e.disposed) throw new ToolError('The document closed.')
  return value
}

/** How deep each engine is in `grouped`: the engines' groups don't nest, so only the outermost one begins and ends. */
const groupDepth = new WeakMap<object, number>()

/** Runs commands as one change, which undo takes back at once. Inside another `grouped`, they're part of that one. */
export function grouped<T>(e: { run(c: { cmd: string }): unknown }, f: () => T): T {
  const depth = groupDepth.get(e) ?? 0
  if (!depth) e.run({ cmd: 'beginGroup' })
  groupDepth.set(e, depth + 1)
  try {
    return f()
  } finally {
    groupDepth.set(e, depth)
    if (!depth) e.run({ cmd: 'endGroup' })
  }
}

/** `#rrggbb` from `#RGB`, `rrggbb` or a few color names; `null` for none. */
export function hexColor(v: string, what: string): string {
  const s = v.trim().toLowerCase()
  const named: Record<string, string> = {
    black: '000000',
    white: 'ffffff',
    red: 'ff0000',
    green: '00a000',
    blue: '0000ff',
    yellow: 'ffff00',
    orange: 'ff8c00',
    purple: '800080',
    gray: '808080',
    grey: '808080',
  }
  if (Object.hasOwn(named, s)) return named[s]
  const m = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/.exec(s)
  if (!m) throw new ToolError(`${what} “${v}” isn’t a color. Give one like "#1F4E79".`)
  return m[1].length === 3 ? [...m[1]].map((c) => c + c).join('') : m[1]
}

/** The same for where a `theme`'s color goes too: `accent1+40`, or what it's read as, `#8FAADC@accent1+40`. */
export function pickedColor(v: string, what: string, theme: ThemeColors): string {
  const [plain, name] = v.trim().split('@')
  const known = themeColor(theme, name ?? plain)
  if (known) return known
  const hex = `#${hexColor(plain, what).toUpperCase()}`
  if (!name) return hex
  // The theme has more of them than there are to pick from.
  if (!/^(dk1|lt1|dk2|lt2|hlink|folHlink)([+-]\d{1,2})?$/.test(name)) throw new ToolError(`The theme has no color “${name}”. It has bg1, tx1, bg2, tx2 and accent1 to accent6.`)
  return `${hex}@${name}`
}

/** A short version of long text, for answers. */
export function clip(text: string, max = 160) {
  const t = text.replace(/\n/g, ' / ')
  return t.length > max ? `${t.slice(0, max - 1)}…` : t
}

export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** A canvas as a picture for an answer. */
export async function canvasPicture(canvas: HTMLCanvasElement): Promise<Picture> {
  try {
    const blob = await new Promise<Blob>((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new ToolError('Couldn’t draw the picture.'))), 'image/jpeg', 0.88))
    const bytes = new Uint8Array(await blob.arrayBuffer())
    let bin = ''
    for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
    return { data: btoa(bin), mimeType: 'image/jpeg' }
  } finally {
    canvas.width = canvas.height = 0
  }
}

/** Where `find` is in `text`: how many times, and the first with some text either side. */
export function found(text: string, find: string, matchCase: boolean): { count: number; around: string } | null {
  const [hay, needle] = matchCase ? [text, find] : [text.toLowerCase(), find.toLowerCase()]
  let count = 0
  let first = -1
  for (let i = hay.indexOf(needle); i >= 0 && needle; i = hay.indexOf(needle, i + needle.length)) {
    if (first < 0) first = i
    count++
  }
  if (!count) return null
  const from = Math.max(0, first - 40)
  const to = Math.min(text.length, first + find.length + 40)
  const around = `${from > 0 ? '…' : ''}${text.slice(from, to)}${to < text.length ? '…' : ''}`.replace(/\n/g, ' / ')
  return { count, around }
}

/** At most this many places in find_text's answer. */
export const MAX_FOUND = 60

export const findTool: Tool = {
  name: 'find_text',
  description:
    'Finds text and says where each match is: paragraph numbers in Word, slide and shape in PowerPoint, cells in Excel. Ignores case unless `match_case`.',
  inputSchema: {
    type: 'object',
    properties: { document: doc, text: { type: 'string', description: 'The text to find.' }, match_case: { type: 'boolean', description: 'Match upper and lower case exactly.' } },
    required: ['document', 'text'],
  },
}

/** find_text's answer from the places found, each a line. */
export function foundAnswer(find: string, places: string[], total: number): string {
  if (!places.length) return `“${find}” isn’t in it.`
  const more = places.length > MAX_FOUND ? `\n(and ${places.length - MAX_FOUND} more places; give longer text to narrow it down)` : ''
  return `${plural(total, 'match', 'matches')} for “${find}”:\n${places.slice(0, MAX_FOUND).join('\n')}${more}`
}
