// A display list in a dark page's colors, for drawing it on a canvas: what `darkHtml`
// (engine/pageColors.ts) does to a page's HTML. Loaded with draw.ts.

import type { PaintItem, StyleSheet } from '../../engine/paint'
import { darkPage, pageColor } from '../../engine/pageColors'
import type { PageRole } from '../../engine/pageColorMap'

type Styles = Pick<StyleSheet, 'style'>
type Group = Extract<PaintItem, { t: 'group' }>

/**
 * The items and styles as the screen shows them: as they are, unless pages are dark. `lines` is what
 * straight lines are, as for `darkHtml`. A slide's chart keeps its real colors, on `paper`.
 */
export function onScreen(items: PaintItem[], styles: Styles, lines: 'border' | 'ink' = 'border', paper = '#ffffff'): { items: PaintItem[]; styles: Styles } {
  if (!darkPage()) return { items, styles }

  const fillOf = (css: string | undefined, role: PageRole, behind?: string) => css && css !== 'none' ? pageColor(css, role, undefined, behind) : css

  /** `line`: they're what a line is filled with. `behind`: the real color a pattern's dots are on. */
  const map = (list: PaintItem[], line: boolean, behind?: string): PaintItem[] =>
    list.map((it, i) => {
      switch (it.t) {
        case 'text':
          // Text outside charts has a style of its own here, numbered below zero.
          return { ...it, s: -1 - it.s }
        case 'rect':
          return { ...it, fill: fillOf(it.fill, line ? 'ink' : 'fill', behind) }
        case 'line':
          return { ...it, color: pageColor(it.color, it.x1 === it.x2 || it.y1 === it.y2 ? lines : 'ink') }
        case 'path':
          return { ...it, fill: fillOf(it.fill, it.ink ? 'ink' : 'fill'), stroke: fillOf(it.stroke, 'ink') }
        case 'group':
          return group(it, line, list[i - 1])
        default:
          return it
      }
    })

  const group = (it: Group, line: boolean, before?: PaintItem): PaintItem => {
    if (it.id === 'chart') return { ...it, items: [{ t: 'rect', x: 0, y: 0, w: it.w, h: it.h, fill: paper }, ...it.items] }
    const out: Group = { ...it }
    if (it.tint) out.tint = pageColor(it.tint, 'fill')
    if (it.ink) out.ink = [pageColor(it.ink[0], 'ink', undefined, it.behind), it.ink[1]]
    if (it.behind) out.behind = pageColor(it.behind, 'ink')
    // A pattern: its dots, over a rectangle of the color behind them.
    out.items = map(it.items, line || !!it.line, it.tile && !it.behind && before?.t === 'rect' ? before.fill : undefined)
    return out
  }

  return {
    items: map(items, false),
    styles: {
      style: (id) => {
        const s = styles.style(id < 0 ? -1 - id : id)
        return s && id < 0 ? { ...s, style: { ...s.style, color: pageColor(s.style.color, 'ink') } } : s
      },
    },
  }
}
