import { mediaOf, pictureOf } from '../media'
import type { PaintItem, StyleSheet } from '../paint'
import type { WordEngine } from './engine'

export interface WordPdfSnapshot {
  pages: ReturnType<WordEngine['paintStandalone']>[]
  styles: Pick<StyleSheet, 'style'>
  media: Map<string, { bytes: Uint8Array; type: string }>
}

/** Capture print drawings before the exporter yields: the tab can change or close meanwhile. */
export function wordPdfSnapshot(editor: WordEngine | null): WordPdfSnapshot | undefined {
  // These views differ from the paper layout of a freshly opened document.
  if (!editor || editor.disposed || !editor.state.markup || editor.state.headerFooter) return
  editor.finishProgressive()
  const pages: WordPdfSnapshot['pages'] = []
  const media: WordPdfSnapshot['media'] = new Map()
  const ids = new Map<number, number>()
  const styles: ReturnType<StyleSheet['style']>[] = []
  const collect = (items: PaintItem[]) => {
    for (const item of items) {
      if (item.t === 'group') collect(item.items)
      if (item.t === 'text') {
        // Standalone items belong to this snapshot. Don't export unused styles accumulated while editing.
        let id = ids.get(item.s)
        if (id === undefined) {
          id = styles.length
          ids.set(item.s, id)
          styles.push(editor.styles.style(item.s))
        }
        item.s = id
      }
      const shown = mediaOf(item)
      const id = shown && pictureOf(shown).id
      if (id && !media.has(id)) {
        const bytes = editor.doc.media(id)
        if (bytes) media.set(id, { bytes, type: editor.doc.mediaType(id) ?? '' })
      }
    }
  }
  for (let i = 0; i < editor.sizes.length; i++) {
    const page = editor.paintStandalone(i)
    collect(page.items)
    pages.push(page)
  }
  // Something was drawn as a box because its code is still loading: the exporter opens the file
  // instead, and waits for it.
  if (editor.waitsForCode) return
  return { pages, media, styles: { style: (id) => styles[id] } }
}
