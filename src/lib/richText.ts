// Formatted text on the clipboard. The engines say how copied text looks (crates/office-engine/src/rich.rs), which goes on it as
// it is, for Writan, and as HTML, for other apps. HTML from other apps is read into the same.

import { isMac } from './platform'

/** What formatted text is on the clipboard as, from a slide or a Word document. */
export const RICH_CLIPBOARD = 'application/x-writan-text'

export interface RichRun {
  /** A line feed is a line break. */
  text: string
  font?: string
  /** In points. */
  size?: number
  /** Off, and not only unsaid, when it's false. */
  bold?: boolean
  italic?: boolean
  underline?: boolean
  strike?: boolean
  /** `rrggbb`, or none for the ink of wherever it goes. */
  color?: string
  highlight?: string
  script?: 'super' | 'sub'
  link?: string
}

export interface RichPara {
  runs: RichRun[]
  align?: 'center' | 'right' | 'justify'
  list?: { numbered: boolean; level: number }
}

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;')

/** Whether the paste that follows is by the shortcut for plain text. */
let plain = false
export const pastesPlain = () => plain
for (const type of ['keydown', 'keyup']) {
  const note = (e: Event) => {
    const { key, metaKey, ctrlKey, shiftKey, altKey } = e as KeyboardEvent
    plain = type === 'keydown' && (isMac ? metaKey : ctrlKey) && shiftKey && !altKey && key?.toLowerCase() === 'v'
  }
  globalThis.addEventListener?.(type, note, true)
}

/** Puts formatted text on the clipboard, for Writan and for other apps. */
export function putRich(data: DataTransfer, paras: RichPara[]) {
  if (!paras.some((p) => p.runs.length)) return
  data.setData(RICH_CLIPBOARD, JSON.stringify(paras))
  data.setData('text/html', richToHtml(paras))
}

/** The formatted text a paste has, or null when it's only plain. */
export function richIn(data: DataTransfer): RichPara[] | null {
  const own = data.getData(RICH_CLIPBOARD)
  if (own) return JSON.parse(own) as RichPara[]
  const html = data.getData('text/html')
  return html ? htmlToRich(html) : null
}

export function richToHtml(paras: readonly RichPara[]): string {
  let out = ''
  /** The lists that are open, outermost first. */
  const open: string[] = []
  const close = (to: number) => {
    while (open.length > to) out += `</li></${open.pop()}>`
  }
  for (const { runs, align, list } of paras) {
    const style = align ? `;text-align:${align}` : ''
    const words = runs.map(runHtml).join('') || '<br>'
    if (!list) {
      close(0)
      out += `<p style="margin:0${style}">${words}</p>`
      continue
    }
    const tag = list.numbered ? 'ol' : 'ul'
    close(list.level + 1)
    if (open.length === list.level + 1) {
      if (open[list.level] === tag) out += '</li>'
      else close(list.level)
    }
    while (open.length < list.level + 1) {
      // A level that's skipped has an item with nothing but the list in it.
      const skipped = open.length < list.level
      out += `<${tag}>${skipped ? '<li style="list-style:none">' : ''}`
      open.push(tag)
    }
    out += `<li style="margin:0${style}">${words}`
  }
  close(0)
  return `<meta charset="utf-8">${out}`
}

function runHtml(r: RichRun): string {
  const lines = [r.underline && 'underline', r.strike && 'line-through'].filter(Boolean).join(' ')
  const style = [
    r.font && `font-family:'${r.font.replace(/['\\;]/g, '')}'`,
    r.size && `font-size:${r.size}pt`,
    r.bold && 'font-weight:bold',
    r.italic && 'font-style:italic',
    lines && `text-decoration:${lines}`,
    r.color && `color:#${r.color}`,
    r.highlight && `background-color:#${r.highlight}`,
  ].filter(Boolean)
  // Spaces in a row, and tabs, are one space in HTML.
  let html = escape(r.text)
    .replace(/\t/g, '<span style="white-space:pre">\t</span>')
    .replace(/ (?= )|^ | $/g, '&nbsp;')
    .replace(/\n/g, '<br>')
  if (r.script) html = r.script === 'sub' ? `<sub>${html}</sub>` : `<sup>${html}</sup>`
  if (style.length) html = `<span style="${escape(style.join(';'))}">${html}</span>`
  return r.link ? `<a href="${escape(r.link)}">${html}</a>` : html
}

// ── Reading HTML

/** Longer HTML than this pastes as plain text. */
const MOST = 5_000_000
/** Deeper elements than this are read as their text. */
const DEEPEST = 200
const SKIPPED = new Set(['STYLE', 'SCRIPT', 'HEAD', 'TITLE', 'TEMPLATE', 'NOSCRIPT', 'SVG', 'IFRAME', 'OBJECT', 'SELECT', 'TEXTAREA'])
const BLOCKS = new Set('ADDRESS ARTICLE ASIDE BLOCKQUOTE CENTER DD DETAILS DIV DL DT FIGCAPTION FIGURE FOOTER FORM H1 H2 H3 H4 H5 H6 HEADER HR LI MAIN NAV OL P PRE SECTION SUMMARY TABLE TR UL'.split(' '))
/** Only spaces between the elements of these. */
const HOLDERS = new Set(['TABLE', 'THEAD', 'TBODY', 'TFOOT', 'TR', 'UL', 'OL', 'DL', 'COLGROUP'])

type Look = Omit<RichRun, 'text'>
interface Around {
  look: Look
  align?: RichPara['align']
  list?: RichPara['list']
  /** How many lists it's in, and whether the nearest is numbered. */
  depth: number
  numbered: boolean
  /** Spaces and line feeds count. */
  pre: boolean
  /** In a table's cell, whose paragraphs are lines of one. */
  cell: boolean
}

/** What HTML says, as paragraphs, or null when there's no text in it. */
export function htmlToRich(html: string): RichPara[] | null {
  if (html.length > MOST) return null
  // Its style sheets are read here and kept from the browser, which can crash on one that's nested deep.
  const [first, ...rest] = html.split(/<style\b/i)
  const parts = rest.map((part) => part.split(/<\/style\s*>/i))
  const doc = new DOMParser().parseFromString(first + parts.map((part) => part.slice(1).join('')).join(''), 'text/html')
  const rules = classRules(parts.map((part) => part[0].slice(part[0].indexOf('>') + 1)))
  const color = colors()
  const paras: RichPara[] = []
  let now: RichPara | null = null

  const start = (at: Around) => (paras.push((now = { runs: [], ...(at.align && { align: at.align }), ...(at.list && { list: at.list }) })), now)
  const add = (text: string, at: Around) => {
    let p = now ?? start(at)
    if (!at.pre) {
      const last = p.runs.at(-1)?.text.at(-1)
      if ((!last || ' \n\t'.includes(last)) && text[0] === ' ') text = text.slice(1)
    }
    if (!text) {
      if (!p.runs.length) paras.pop(), (now = null)
      return
    }
    const last = p.runs.at(-1)
    if (last && sameLook(last, at.look)) last.text += text
    else p.runs.push({ ...at.look, text })
  }
  /** The next words start a new paragraph, or in a cell, a new line. */
  const end = (at: Around) => {
    if (!at.cell) {
      // Spaces at its end are how the HTML is written.
      const last = now?.runs.at(-1)
      if (last && !at.pre) last.text = withoutEnd(last.text, ' ')
      return void (now = null)
    }
    if (now?.runs.length && !'\n\t'.includes(now.runs.at(-1)!.text.at(-1)!)) add('\n', { ...at, pre: true })
  }

  const walk = (node: Node, at: Around, deep: number) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const text = node.nodeValue ?? ''
      if (at.pre) return text.split(/\r\n?|\n/).forEach((line, i) => (i && (at.cell ? add('\n', at) : (now ?? start(at), (now = null))), line && add(line, at)))
      if (HOLDERS.has(node.parentElement?.tagName ?? '')) return
      return add(text.replace(/[ \t\r\n\f]+/g, ' '), at)
    }
    if (!(node instanceof Element) || SKIPPED.has(node.tagName.toUpperCase())) return
    const tag = node.tagName
    if (tag === 'BR') {
      return add('\n', { ...at, pre: true })
    }
    const own = node.getAttribute('style') ?? ''
    const said = own.slice(0, 4000)
    const inline = { ...rules(node), ...declarations(own) }
    if (inline.display === 'none' || inline.visibility === 'hidden') return
    const next: Around = { ...at, look: lookOf(node, inline, at.look, color), pre: inline['white-space'] ? /^pre|^break-spaces/.test(inline['white-space']) : at.pre || tag === 'PRE' }
    const align = inline['text-align'] ?? node.getAttribute('align')?.toLowerCase()
    if (align) next.align = align === 'center' || align === 'right' || align === 'justify' ? align : undefined

    // Word and PowerPoint write their lists as paragraphs with the mark typed in front.
    if (/mso-list:\s*ignore/i.test(said) || /mso-special-format:/i.test(said)) {
      const mark = (node.textContent ?? '').slice(0, 40)
      next.list = { numbered: /[0-9a-z]\s*[.)]/i.test(mark), level: at.list?.level ?? 0 }
      const p = now ?? start(next)
      p.list = next.list
      return
    }
    const level = /mso-list:[^;]*level(\d)/i.exec(said)
    if (level) next.list = { numbered: false, level: Number(level[1]) - 1 }

    if (tag === 'UL' || tag === 'OL') {
      next.depth++
      next.numbered = tag === 'OL'
    }
    if (tag === 'LI') next.list = { numbered: next.numbered, level: Math.max(0, Math.min(8, next.depth - 1)) }
    const block = BLOCKS.has(tag)
    if (block && tag !== 'TR') end(at)
    if (tag === 'TR' && !at.cell) now = null
    if (tag === 'TD' || tag === 'TH') {
      const p = now as RichPara | null
      const first = !node.previousElementSibling
      if (p?.runs.length) p.runs.at(-1)!.text = withoutEnd(p.runs.at(-1)!.text, '\n')
      if (!first) add('\t', { ...at, pre: true })
      next.cell = true
    }
    // A paragraph with nothing in it is an empty line.
    const count = paras.length
    if (deep > DEEPEST) add((node.textContent ?? '').replace(/\s+/g, ' '), next)
    else for (const child of node.childNodes) walk(child, next, deep + 1)
    if (tag === 'P' && !at.cell && paras.length === count) start({ ...next, list: undefined })
    if (block && tag !== 'TR') end(at)
    if (tag === 'TR' && !at.cell) now = null
  }
  walk(doc.body, { look: {}, depth: 0, numbered: false, pre: false, cell: false }, 0)

  for (const p of paras) {
    const last = p.runs.at(-1)
    // The last break in a paragraph only ends its line.
    if (last) last.text = withoutEnd(last.text, '\n')
    p.runs = p.runs.filter((r) => r.text)
    // An empty line is written as a space that doesn't break.
    if (p.runs.every((r) => !r.text.replace(/\u00a0/g, '').trim())) p.runs = []
  }
  while (paras.length && !paras[0].runs.length) paras.shift()
  while (paras.length && !paras.at(-1)!.runs.length) paras.pop()
  return paras.length ? paras : null
}

/** Without any of `end` at its end. */
function withoutEnd(text: string, end: string) {
  let at = text.length
  while (at && text[at - 1] === end) at--
  return text.slice(0, at)
}

const sameLook = ({ text: _, ...a }: RichRun, b: Look) => {
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]) as Set<keyof Look>
  return [...keys].every((k) => a[k] === b[k])
}

/** Fonts that are only a kind of font, or the system's. */
const GENERIC = /^(serif|sans-serif|monospace|cursive|fantasy|system-ui|ui-[a-z-]+|-apple-system|blinkmacsystemfont|inherit|initial|unset|revert|math|emoji|var\(.*)$/i

function lookOf(el: Element, css: Record<string, string>, around: Look, color: (css: string) => string | undefined): Look {
  const look: Look = { ...around }
  const tag = el.tagName
  const set = (key: 'color' | 'highlight', value: string | undefined) => {
    if (value) look[key] = value
    else delete look[key]
  }
  if (tag === 'B' || tag === 'STRONG' || tag === 'TH' || /^H[1-6]$/.test(tag)) look.bold = true
  if (tag === 'I' || tag === 'EM' || tag === 'CITE') look.italic = true
  if (tag === 'U' || tag === 'INS') look.underline = true
  if (tag === 'S' || tag === 'STRIKE' || tag === 'DEL') look.strike = true
  if (tag === 'SUP') look.script = 'super'
  if (tag === 'SUB') look.script = 'sub'
  const weight = css['font-weight']
  if (weight) look.bold = weight === 'bold' || weight === 'bolder' || Number(weight) >= 600
  if (css['font-style']) look.italic = /italic|oblique/.test(css['font-style'])
  const lines = css['text-decoration-line'] ?? css['text-decoration']
  if (lines) {
    if (/underline/.test(lines)) look.underline = true
    if (/line-through/.test(lines)) look.strike = true
  }
  const raised = css['vertical-align']
  if (raised === 'super' || raised === 'sub') look.script = raised
  const size = css['font-size'] && points(css['font-size'], around.size)
  if (size) look.size = Math.round(size * 2) / 2
  const face = css['font-family'] ?? el.getAttribute('face')
  if (face) {
    const first = face.split(',')[0].trim().replace(/^['"]|['"]$/g, '')
    if (first && !GENERIC.test(first)) look.font = first
  }
  const ink = css.color ?? (tag === 'FONT' ? el.getAttribute('color') : null)
  if (ink) set('color', color(ink))
  // What's behind a paragraph or a cell isn't a highlight.
  const back = BLOCKS.has(tag) || tag === 'TD' || tag === 'TH' ? null : (css['background-color'] ?? css.background)
  if (back) set('highlight', color(back))
  if (tag === 'MARK' && !look.highlight) look.highlight = 'ffff00'
  const to = tag === 'A' ? el.getAttribute('href')?.trim() : null
  if (to && /^(https?:\/\/|mailto:|tel:)/i.test(to)) look.link = to
  return look
}

const UNITS: Record<string, number> = { pt: 1, px: 0.75, pc: 12, in: 72, cm: 72 / 2.54, mm: 72 / 25.4 }

/** A CSS length in points, or none for a size by name. */
function points(css: string, around = 12): number | undefined {
  const [, n, unit] = /^([\d.]+)([a-z%]+)$/.exec(css) ?? []
  const by = unit === 'em' ? around : unit === '%' ? around / 100 : unit === 'rem' ? 12 : UNITS[unit]
  const size = Number(n) * by
  return size >= 1 && size <= 1638 ? size : undefined
}

/** Reads CSS colors as `rrggbb`. None for one that's see-through, and for a page's own black, white and grays near them: that's
 * the ink or the paper there, and a slide has its own. */
function colors() {
  let canvas: CanvasRenderingContext2D | null | undefined
  const known = new Map<string, string | undefined>()
  const read = (css: string) => {
    let hex = /^#[0-9a-f]{6}$/.test(css) ? css : ''
    if (!hex) {
      canvas ??= document.createElement('canvas').getContext('2d')
      if (!canvas) return
      // What isn't a color leaves it as it was.
      canvas.fillStyle = '#000000'
      canvas.fillStyle = css
      hex = String(canvas.fillStyle)
      if (!/^#[0-9a-f]{6}$/.test(hex)) {
        const [r, g, b, a] = (/^rgba\((.*)\)$/.exec(hex)?.[1] ?? '').split(',').map(Number)
        if (!(a >= 0.5)) return
        hex = `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`
      }
    }
    const parts = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16))
    const [low, high] = [Math.min(...parts), Math.max(...parts)]
    if (high - low <= 24 && (high <= 0x40 || low >= 0xd0)) return
    return hex.slice(1)
  }
  return (css: string) => {
    if (!known.has(css)) known.set(css, read(css))
    return known.get(css)
  }
}

/** The CSS that counts. */
const READ = new Set(['display', 'visibility', 'white-space', 'text-align', 'font-weight', 'font-style', 'font-size', 'font-family', 'text-decoration', 'text-decoration-line', 'vertical-align', 'color', 'background', 'background-color'])

function declarations(css: string): Record<string, string> {
  const out: Record<string, string> = {}
  for (const part of css.split(';')) {
    const at = part.indexOf(':')
    if (at <= 0) continue
    const [name, value] = [part.slice(0, at).trim().toLowerCase(), part.slice(at + 1).replace('!important', '').trim()]
    if (READ.has(name)) out[name] = name === 'font-family' ? value : value.toLowerCase()
  }
  return out
}

/** What the style sheets in the HTML say of an element, by its tag and classes: Word and Excel put their formatting there. */
function classRules(sheets: string[]): (el: Element) => Record<string, string> {
  const said = new Map<string, Record<string, string>>()
  for (const sheet of sheets) {
    // Without comments. Word puts all of it in one of HTML's.
    const css = sheet.replaceAll('<!--', '').replaceAll('-->', '').split('/*').map((part, i) => (i ? part.split('*/').slice(1).join('*/') : part)).join('')
    for (const rule of css.split('}')) {
      const open = rule.indexOf('{')
      // Not a rule in another, such as one for print.
      if (open < 0 || rule.indexOf('{', open + 1) >= 0) continue
      const body = declarations(rule.slice(open + 1))
      for (const selector of rule.slice(rule.lastIndexOf(';', open) + 1, open).split(',')) {
        const name = selector.trim().toLowerCase()
        if (!name || !/^[a-z0-9]*(\.[\w-]+)?$/.test(name)) continue
        const known = said.get(name)
        if (known) Object.assign(known, body)
        else said.set(name, { ...body })
      }
    }
  }
  if (!said.size) return () => ({})
  return (el) => {
    const tag = el.tagName.toLowerCase()
    const classes = [...el.classList].map((c) => `.${c.toLowerCase()}`)
    return Object.assign({}, ...[tag, ...classes, ...classes.map((c) => tag + c)].map((name) => said.get(name)))
  }
}
