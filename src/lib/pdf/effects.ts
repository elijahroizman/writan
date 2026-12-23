// Shadows, glows, soft edges and reflections in an exported PDF. PDF has no blur, so each is drawn
// on a canvas and goes in as a picture; everything else on the page stays text and vectors.

import { layerBox, layerCoverage, layerPicture } from '../../collab/agents/picture'
import { MediaCache, type PaintItem, type StyleSheet } from '../../engine/paint'
import { encodeCanvas } from '../images/decode'
import { yieldToMain } from '../images/mediaClient'
import { pdfFont } from './fonts'

type Layer = Extract<PaintItem, { t: 'group' }>
type Picture = { id: string; box: NonNullable<ReturnType<typeof layerBox>> }

/** Added to a style's number for the same style in the PDF's own font. */
const PDF_STYLE = 1 << 24

/** How many are drawn at once: each holds a canvas until it's encoded. */
const AT_ONCE = 4

const isEffect = (it: Layer) => !!(it.tint || it.blur || it.soft || it.fade)

/**
 * Draws a document's effects as pictures. The same one on many slides is drawn once. Putting them in is
 * apart from drawing them so that the PDF's fonts and engine can load meanwhile.
 */
export class EffectPictures {
  private made = new Map<string, Picture | null>()
  private jobs: (Picture & { layer: Layer })[] = []
  /** The PDF's font for each of the page's. */
  private fonts = new Map<string, string>()
  private images: MediaCache
  private extra: Map<string, Uint8Array>
  private styles: Pick<StyleSheet, 'style'>
  /** Whether the PDF's bundled fonts have all of a text's characters. */
  private bundled: (text: string) => boolean
  /** How solid one color is over a picture, as the PDF writer takes it. */
  private mask: (alpha: Uint8Array<ArrayBuffer>, width: number, height: number, color: string) => Promise<Uint8Array> | undefined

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

  /** The items with a picture in place of each effect. `draw` has yet to draw them. */
  replace(items: PaintItem[]): PaintItem[] {
    return items.flatMap((it): PaintItem[] => {
      if (it.t !== 'group') return [it]
      if (!isEffect(it)) return [{ ...it, items: this.replace(it.items) }]
      const key = keyOf(it)
      let p = this.made.get(key)
      if (p === undefined) {
        const layer = { ...it, x: 0, y: 0 }
        const box = layerBox(layer)
        p = box && { id: `__wpdf_effect_${this.made.size}`, box }
        if (p) this.jobs.push({ ...p, layer })
        this.made.set(key, p)
      }
      return p ? [{ t: 'image', media: p.id, x: it.x + p.box.x, y: it.y + p.box.y, w: p.box.w, h: p.box.h }] : []
    })
  }

  /** Draws the pictures `replace` put in. */
  async draw(signal?: AbortSignal): Promise<void> {
    const jobs = this.jobs.splice(0)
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
    for (const job of jobs) job.layer = { ...job.layer, items: inPdfFont(job.layer.items) }
    await Promise.all(
      [...this.fonts].map(async ([css, known]) => {
        if (known) return
        const font = await pdfFont(css)
        this.fonts.set(css, font)
        await document.fonts.load(font).catch(() => [])
      }),
    )
    // Between them the page gets a turn, which WebKit also needs to load a worker's files.
    let last = -Infinity
    let turn = Promise.resolve()
    const next = () => (turn = turn.then(async () => {
      if (performance.now() - last < 5) return
      await yieldToMain()
      last = performance.now()
    }))
    for (let i = 0; i < jobs.length; i += AT_ONCE) {
      await Promise.all(
        jobs.slice(i, i + AT_ONCE).map(async ({ id, box, layer }) => {
          await next()
          signal?.throwIfAborted()
          if (layer.tint && !layer.soft && !layer.fade && !layer.path) {
            const { alpha, width, height } = await layerCoverage(layer, box, this.styles, this.images)
            const mask = await this.mask(alpha, width, height, layer.tint)
            if (mask) return void this.extra.set(id, mask)
          }
          const canvas = await layerPicture(layer, box, this.styles, this.images)
          try {
            this.extra.set(id, await encodeCanvas(canvas, 'image/png'))
          } finally {
            canvas.width = canvas.height = 0
          }
        }),
      )
    }
  }

  dispose() {
    this.images.dispose()
    this.made.clear()
  }
}

/** What an effect looks like, wherever it is. */
const keyOf = (it: Layer) => JSON.stringify({ ...it, x: 0, y: 0 })
