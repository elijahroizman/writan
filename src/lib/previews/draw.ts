// Draws Home's preview of an open document from what its editor already has: Word's first page
// and the first slide from the engine's display list (the same items the editor shows, onto a
// canvas with the fonts already loaded), the top left of the sheet on show, the PDF sidebar's
// thumbnail of page 1 (a LaTeX file's compiled PDF too), the image viewer's canvas, and the first
// lines of a note or text file. All in the colors pages have on screen (engine/pageColors.ts).
// Nothing here opens or lays out a file. What isn't all there yet (fonts, code that loads on demand,
// the rest of a layout) is waited for or gives null: a stored preview stays until the file changes.
// Loaded lazily, when a preview is due.

import { draw } from '../../collab/agents/picture'
import type { PaintItem, PaintStyle } from '../../engine/paint'
import { pageColor } from '../../engine/pageColors'
import type { PageRole } from '../../engine/pageColorMap'
import type { SheetsEngine } from '../../engine/sheets/engine'
import type { SlidesEngine } from '../../engine/slides/engine'
import type { WordEngine } from '../../engine/word/engine'
import type { DocStore } from '../../editors/pdf/engine/store'
import { Priority } from '../../editors/pdf/engine/protocol'
import { onScreen } from './dark'

/** Previews are this wide in pixels: sharp on a 2x screen at the card's size. */
export const PREVIEW_WIDTH = 320
/** A page shows its top, this tall for its width: what fits in the card. */
const PAGE_ASPECT = 1.2
/** A picture shows whole and fills more of the card, so it has more pixels. */
const IMAGE_SIZE = 400

/** A color of white paper as pages show it now. */
const shown = (css: string, role: PageRole = 'ink') => pageColor(css, role)
const paperNow = () => shown('#ffffff', 'fill')

/** Word: the top of the first page, once the document is laid out whole. */
export async function wordPreview(e: WordEngine): Promise<HTMLCanvasElement | null> {
  if (!e.state.page.total || e.partial) return null
  const paint = () => e.withFonts(() => e.paintStandalone(0))
  let p = await paint()
  if (!(await e.drewWhole())) p = await paint()
  if (!p.width) return null
  const view = { x: 0, y: 0, w: p.width, h: Math.min(p.height, p.width * PAGE_ASPECT) }
  return draw({ width: p.width, height: p.height, ...onScreen(p.items, e.styles), media: e.media, paper: paperNow() }, PREVIEW_WIDTH / p.width, [], view)
}

/** PowerPoint: the first slide. */
export async function slidesPreview(e: SlidesEngine): Promise<HTMLCanvasElement | null> {
  if (!e.slides.length || !e.width) return null
  await e.outlined()
  const items = await e.drawWhole(() => e.paintItems(0), { outlines: true })
  // As the editor shows it: a dark slide, or one on a picture, stays as it is on a dark page.
  const { paper } = e.screenHtml(0)
  const look = paper ? { ...onScreen(items, e.styles, 'ink', paper), paper: paperNow() } : { items, styles: e.styles }
  return draw({ width: e.width, height: e.height, ...look, media: e.media }, PREVIEW_WIDTH / e.width)
}

/** Excel and CSV: the top left of the sheet on show, with light grid lines, as a 3:2 picture. */
export async function sheetPreview(e: SheetsEngine): Promise<HTMLCanvasElement | null> {
  const s = e.state.sheet
  // Five or six columns across, so the numbers still read at the card's size.
  const paint = () => {
    const g = e.geometryOf(s)
    if (!g.width || !g.height) return null
    const w = Math.min(480, g.width)
    const view = { x: g.left(0, w), y: 0, w, h: Math.min(320, g.height) }
    const c1 = Math.min(g.colAt(view.w), g.info.cols - 1)
    const r1 = Math.min(g.rowAt(view.h), g.info.rows - 1)
    const painted = JSON.parse(e.doc.paint(s, 0, r1 + 1, 0, c1 + 1)) as { items: PaintItem[]; styles: PaintStyle[] }
    e.styles.add(painted.styles)
    return { g, view, c1, r1, painted }
  }
  // Fonts first, as they can move rows, and what's on them. The pictures bring the code that styles a PivotTable's cells too.
  await e.withFonts(paint)
  const pictures = await e.paintPictures(s, true)
  const cellsNow = await e.withFonts(paint)
  if (!cellsNow) return null
  const { g, view, c1, r1, painted } = cellsNow
  // Grid lines first, so filled cells cover them as they do in the editor.
  const items: PaintItem[] = []
  for (let c = 1; c <= c1 + 1; c++) items.push({ t: 'line', x1: g.left(g.x(c), 0), y1: 0, x2: g.left(g.x(c), 0), y2: view.h, color: '#e2e2e2', w: 1 })
  for (let r = 1; r <= r1 + 1; r++) items.push({ t: 'line', x1: view.x, y1: g.y(r), x2: view.x + view.w, y2: g.y(r), color: '#e2e2e2', w: 1 })
  items.push(...painted.items)
  const cells = onScreen(items, e.styles)
  const over = onScreen(pictures.filter(({ view: p }) => p.x < view.w && p.y < view.h).map(({ item }) => item), e.styles, 'ink')
  return draw({ width: g.width, height: g.height, items: [...cells.items, ...over.items], styles: cells.styles, media: e.media, paper: paperNow() }, PREVIEW_WIDTH / view.w, [], view)
}

/**
 * PDF: page 1's sidebar thumbnail, made (at low priority, and kept for the sidebar) if there isn't
 * one yet.
 */
export async function pdfPreview(store: DocStore): Promise<HTMLCanvasElement | null> {
  if (!store.pages.length) return null
  const thumb = await store.loadThumb(0, new AbortController().signal, Priority.thumbnails + 5)
  if (!thumb) return null
  const img = new Image()
  img.src = thumb.url
  try {
    await img.decode()
  } catch {
    return null
  }
  const width = Math.min(PREVIEW_WIDTH, img.naturalWidth)
  const scale = width / img.naturalWidth
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = Math.max(1, Math.round(Math.min(img.naturalHeight * scale, width * PAGE_ASPECT)))
  const ctx = canvas.getContext('2d')!
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(img, 0, 0, width, img.naturalHeight * scale)
  return canvas
}

type Block = { kind: 'h1' | 'h2' | 'h3' | 'p' | 'li' | 'quote' | 'code' | 'hr'; text: string }

/** The first blocks of a Markdown note, its marks taken out. */
function markdownBlocks(src: string): Block[] {
  const blocks: Block[] = []
  let para: string[] = []
  let code = false
  const flush = () => {
    if (para.length) blocks.push({ kind: 'p', text: para.join(' ') })
    para = []
  }
  const inline = (s: string) =>
    s
      .replace(/!\[[^\]]*\]\([^)]*\)/g, '')
      .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
      .replace(/(\*\*|__|\*|_|`|~~)/g, '')
      .replace(/<[^>]+>/g, '')
      .trim()
  for (const line of src.split('\n')) {
    if (blocks.length > 40) break
    if (/^\s*(```|~~~)/.test(line)) {
      flush()
      code = !code
      continue
    }
    if (code) {
      blocks.push({ kind: 'code', text: line })
      continue
    }
    const h = /^(#{1,6})\s+(.*)$/.exec(line)
    if (h) {
      flush()
      blocks.push({ kind: h[1].length === 1 ? 'h1' : h[1].length === 2 ? 'h2' : 'h3', text: inline(h[2]) })
    } else if (/^\s*([-*_])\s*\1\s*\1[\s\-*_]*$/.test(line)) {
      flush()
      blocks.push({ kind: 'hr', text: '' })
    } else if (/^\s*([-*+]|\d+[.)])\s+/.test(line)) {
      flush()
      blocks.push({ kind: 'li', text: inline(line.replace(/^\s*([-*+]|\d+[.)])\s+(\[[ xX]\]\s+)?/, '')) })
    } else if (/^\s*>/.test(line)) {
      flush()
      blocks.push({ kind: 'quote', text: inline(line.replace(/^\s*>\s?/, '')) })
    } else if (!line.trim()) flush()
    else if (/^\s*\|?[\s:-]+\|[\s|:-]*$/.test(line)) continue
    else para.push(inline(line.replace(/\|/g, ' ')))
  }
  flush()
  return blocks
}

/** Writes `text` from (x, y) wrapped to `width`; returns the y after its last line. */
function wrap(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, width: number, lineHeight: number, bottom: number) {
  let line = ''
  for (const word of text.split(/\s+/)) {
    if (!word) continue
    const next = line ? `${line} ${word}` : word
    if (line && ctx.measureText(next).width > width) {
      ctx.fillText(line, x, y)
      y += lineHeight
      if (y > bottom) return y
      line = word
    } else line = next
  }
  if (line) {
    ctx.fillText(line, x, y)
    y += lineHeight
  }
  return y
}

function paper(height: number) {
  const canvas = document.createElement('canvas')
  canvas.width = PREVIEW_WIDTH
  canvas.height = height
  const ctx = canvas.getContext('2d')!
  ctx.fillStyle = paperNow()
  ctx.fillRect(0, 0, canvas.width, canvas.height)
  ctx.textBaseline = 'alphabetic'
  return { canvas, ctx }
}

/** The whole picture, with what's see-through in it left so. */
export function imagePreview(image: HTMLCanvasElement): HTMLCanvasElement {
  const scale = Math.min(1, IMAGE_SIZE / Math.max(image.width, image.height))
  const [width, height] = [image.width, image.height].map((v) => Math.max(1, Math.round(v * scale)))
  // By halves: WebKit skips pixels when it shrinks a picture further at once, which breaks up small text.
  let from = image
  for (let by = 2 ** Math.max(0, Math.ceil(Math.log2(1 / scale)) - 1); ; by /= 2) {
    const canvas = document.createElement('canvas')
    canvas.width = width * by
    canvas.height = height * by
    canvas.getContext('2d')!.drawImage(from, 0, 0, canvas.width, canvas.height)
    if (from !== image) from.width = from.height = 0
    if (by === 1) return canvas
    from = canvas
  }
}

const cssVar = (name: string, fallback: string) => getComputedStyle(document.documentElement).getPropertyValue(name).trim() || fallback

/** Markdown: the top of the note as the reading view lays it out, scaled to the picture. */
export function markdownPreview(src: string): HTMLCanvasElement {
  const height = Math.round(PREVIEW_WIDTH * PAGE_ASPECT)
  const { canvas, ctx } = paper(height)
  const font = cssVar('--font-ui', 'system-ui, sans-serif')
  const mono = cssVar('--font-mono', 'ui-monospace, monospace')
  // The reading view is 856px wide with 48px padding and 15.5px text; this is it at 320px.
  const s = PREVIEW_WIDTH / 856
  const pad = 48 * s
  const width = PREVIEW_WIDTH - pad * 2
  let y = pad
  for (const b of markdownBlocks(src.slice(0, 6000))) {
    if (y > height) break
    if (b.kind === 'hr') {
      ctx.fillStyle = shown('#e4e4e7', 'border')
      ctx.fillRect(pad, y, width, 1)
      y += 16 * s
      continue
    }
    const size = b.kind === 'h1' ? 30 : b.kind === 'h2' ? 23 : b.kind === 'h3' ? 18 : b.kind === 'code' ? 13.5 : 15.5
    const lh = size * s * (b.kind.startsWith('h') ? 1.3 : 1.7)
    const weight = b.kind.startsWith('h') ? 600 : 400
    ctx.font = `${weight} ${size * s}px ${b.kind === 'code' ? mono : font}`
    if (b.kind.startsWith('h')) y += (b.kind === 'h1' ? 4 : 14) * s
    const indent = b.kind === 'li' || b.kind === 'quote' ? 22 * s : 0
    const top = y
    ctx.fillStyle = shown(b.kind === 'quote' ? '#6b6b70' : b.kind === 'code' ? '#3f3f46' : '#1f1f22')
    if (b.kind === 'li') ctx.fillText('•', pad + 8 * s, y + lh * 0.75)
    y = wrap(ctx, b.text || ' ', pad + indent, y + lh * 0.75, width - indent, lh, height) - lh * 0.75
    if (b.kind === 'quote') {
      ctx.fillStyle = shown('#d4d4d8', 'border')
      ctx.fillRect(pad, top, 3 * s, y - top)
    }
    y += b.kind === 'p' ? 14 * s : b.kind.startsWith('h') ? 8 * s : 2 * s
  }
  return canvas
}

/** Text: the first lines, in the editor's monospaced type. */
export function textPreview(src: string): HTMLCanvasElement {
  const height = Math.round(PREVIEW_WIDTH * PAGE_ASPECT)
  const { canvas, ctx } = paper(height)
  const s = PREVIEW_WIDTH / 760
  const size = 14 * s
  const lh = size * 1.6
  const pad = 32 * s
  ctx.font = `${size}px ${cssVar('--font-mono', 'ui-monospace, monospace')}`
  ctx.fillStyle = shown('#1f1f22')
  let y = pad + lh * 0.75
  for (const line of src.slice(0, 6000).split('\n')) {
    if (y > height) break
    y = line.trim() ? wrap(ctx, line, pad, y, PREVIEW_WIDTH - pad * 2, lh, height) : y + lh
  }
  return canvas
}
