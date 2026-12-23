import { mediaOf, pictureOf } from '../media'
import type { PaintItem, StyleSheet } from '../paint'
import type { SlidesEngine } from './engine'

export interface SlidesPdfSnapshot {
  width: number
  height: number
  pages: PaintItem[][]
  styles: Pick<StyleSheet, 'style'>
  media: Map<string, { bytes: Uint8Array; type: string }>
}

/** Capture the visible slides before the first await. The tab can change or close during export. */
export function slidesPdfSnapshot(engine: SlidesEngine): SlidesPdfSnapshot | undefined {
  if (engine.disposed) return
  const pages: PaintItem[][] = []
  const media: SlidesPdfSnapshot['media'] = new Map()
  const ids = new Map<number, number>()
  const styles: ReturnType<StyleSheet['style']>[] = []
  const collect = (items: PaintItem[]) => {
    for (const item of items) {
      if (item.t === 'group') collect(item.items)
      if (item.t === 'text') {
        // Only these fresh display lists use the compact ids. Editor styles keep their original ids.
        let id = ids.get(item.s)
        if (id === undefined) {
          id = styles.length
          ids.set(item.s, id)
          styles.push(engine.styles.style(item.s))
        }
        item.s = id
      }
      const shown = mediaOf(item)
      const id = shown && pictureOf(shown).id
      if (id && !media.has(id)) {
        const bytes = engine.doc.media(id)
        if (bytes) media.set(id, { bytes, type: engine.doc.mediaType(id) ?? '' })
      }
    }
  }
  for (const [i, slide] of engine.slides.entries()) {
    if (slide.hidden) continue
    const items = engine.paintItems(i, true)
    collect(items)
    pages.push(items)
  }
  return { width: engine.width, height: engine.height, pages, media, styles: { style: (id) => styles[id] } }
}
