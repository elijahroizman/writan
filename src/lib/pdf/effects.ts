// Shadows, glows, soft edges and reflections in an exported PDF. PDF has no blur, so each is drawn
// on a canvas and goes in as a picture; everything else on the page stays text and vectors.

import { layerPicture } from '../../collab/agents/picture'
import { MediaCache, type PaintItem, type StyleSheet } from '../../engine/paint'
import { encodeCanvas } from '../images/decode'
import { pdfFont } from './fonts'

type Layer = Extract<PaintItem, { t: 'group' }>

/** Added to a style's number for the same style in the PDF's own font. */
const PDF_STYLE = 1 << 24

/** How many are drawn at once: each holds a canvas until it's encoded. */
const AT_ONCE = 4

const isEffect = (it: Layer) => !!(it.tint || it.blur || it.soft || it.fade)

/** Draws a document's effects as pictures. The same one on many slides is drawn once. */
export class EffectPictures {
  private made = new Map<string, { id: string; x: number; y: number; w: number; h: number } | null>()
  /** The PDF's font for each of the page's. */
  private fonts = new Map<string, string>()
  private images: MediaCache
  private extra: Map<string, Uint8Array>
  private styles: Pick<StyleSheet, 'style'>
  /** Whether the PDF's bundled fonts have all of a text's characters. */
  private bundled: (text: string) => boolean
  /** A canvas in one color as the PDF writer's mask, if it is in one. */
  private mask: (canvas: HTMLCanvasElement, color: string) => Promise<Uint8Array> | undefined

  constructor(styles: Pick<StyleSheet, 'style'>, lookup: (id: string) => { bytes: Uint8Array | undefined; type: string } | null, extra: Map<string, Uint8Array>, bundled: (text: string) => boolean, mask: EffectPictures['mask']) {
    this.bundled = bundled
    this.mask = mask
    this.styles = {
      style: (id) => {
        const s = styles.style(id < PDF_STYLE ? id : id - PDF_STYLE)
        return s && id >= PDF_STYLE ? { ...s, style: { ...s.style, font: this.fonts.get(s.style.font) ?? s.style.font } } : s
      },
    }
    this.extra = extra
    this.images = new MediaCache((id) => {
      const m = lookup(id)
      return m?.bytes ? { bytes: m.bytes, type: m.type } : null
    })
  }

  /** The items with a picture in place of each effect. */
  async replace(items: PaintItem[], signal?: AbortSignal): Promise<PaintItem[]> {
    const wanted = new Map<string, Layer>()
    const find = (list: PaintItem[]) => {
      for (const it of list) {
        if (it.t !== 'group') continue
        if (!isEffect(it)) find(it.items)
        else if (!this.made.has(keyOf(it))) wanted.set(keyOf(it), it)
      }
    }
    find(items)
    const jobs = [...wanted]
    // A shadow's letters have to be the ones the PDF draws over it, not those of a font only this
    // computer has. Text the bundled fonts lack is drawn with the computer's in the PDF too.
    const inPdfFont = (list: PaintItem[]): PaintItem[] =>
      list.map((it) => {
        if (it.t === 'group') return { ...it, items: inPdfFont(it.items) }
        if (it.t !== 'text' || !this.bundled(it.text)) return it
        const s = this.styles.style(it.s)
        if (s && !this.fonts.has(s.style.font)) this.fonts.set(s.style.font, '')
        return { ...it, s: it.s + PDF_STYLE }
      })
    for (const job of jobs) job[1] = { ...job[1], items: inPdfFont(job[1].items) }
    await Promise.all(
      [...this.fonts].map(async ([css, known]) => {
        if (known) return
        const font = await pdfFont(css)
        this.fonts.set(css, font)
        await document.fonts.load(font).catch(() => [])
      }),
    )
    for (let i = 0; i < jobs.length; i += AT_ONCE) {
      signal?.throwIfAborted()
      await Promise.all(
        jobs.slice(i, i + AT_ONCE).map(async ([key, it]) => {
          const drawn = await layerPicture({ ...it, x: 0, y: 0 }, this.styles, this.images)
          if (!drawn) return this.made.set(key, null)
          const { canvas, box } = drawn
          try {
            // A shadow is one color, more or less solid, which is all of it the PDF needs.
            const mask = it.tint ? this.mask(canvas, it.tint) : undefined
            const bytes = (await mask) ?? (await encodeCanvas(canvas, 'image/png'))
            const id = `__wpdf_effect_${this.made.size}`
            this.made.set(key, { id, ...box })
            this.extra.set(id, bytes)
          } finally {
            canvas.width = canvas.height = 0
          }
        }),
      )
    }
    const put = (list: PaintItem[]): PaintItem[] =>
      list.flatMap((it): PaintItem[] => {
        if (it.t !== 'group') return [it]
        if (!isEffect(it)) return [{ ...it, items: put(it.items) }]
        const p = this.made.get(keyOf(it))
        return p ? [{ t: 'image', media: p.id, x: it.x + p.x, y: it.y + p.y, w: p.w, h: p.h }] : []
      })
    return put(items)
  }

  dispose() {
    this.images.dispose()
    this.made.clear()
  }
}

/** What an effect looks like, wherever it is. */
const keyOf = (it: Layer) => JSON.stringify({ ...it, x: 0, y: 0 })
