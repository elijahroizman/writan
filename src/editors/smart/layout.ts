import type { TabbedSidebarKind } from '../../state/settings'
import type { Moment } from './choose'

/** How tall each block is before it has been drawn once, in pixels. */
export const HEIGHTS: Record<TabbedSidebarKind, Partial<Record<string, number>>> = {
  docx: { text: 180, 'text-more': 110, image: 220, effects: 150, 'alt-text': 96, 'alt-shape': 96, 'alt-table': 96, paragraph: 142, spacing: 180, 'header-footer': 150, equation: 110, table: 348, 'table-more': 203, insert: 234, comments: 110, page: 292, restriction: 110, references: 202, check: 72, file: 70 },
  pptx: { insert: 202, equation: 110, chart: 330, table: 200, cells: 230, text: 180, 'text-more': 146, fill: 180, effects: 150, object: 220, link: 74, 'alt-text': 132, 'alt-shape': 132, slide: 180, footers: 182, 'footers-more': 110, transition: 74, animations: 110, comments: 110, design: 146, theme: 308, size: 146, check: 72, present: 138 },
  xlsx: { pivot: 380, sparklines: 220, cells: 250, link: 108, comments: 110, 'rows-columns': 202, 'sort-filter': 138, 'table-more': 144, 'alt-table': 96, chart: 138, encoding: 74, conditional: 106, validation: 144, sheet: 316, 'page-setup': 330, 'print-more': 425, check: 72, file: 70 },
}

/** The block people use most, which is always at the top when it shows. */
export const MAIN: Record<TabbedSidebarKind, string> = { docx: 'text', pptx: 'insert', xlsx: 'cells' }

/** With this much room, in pixels, the main block always shows. With less, it could keep out what's needed. */
export const TALL = 700

/** Blocks for when a document is done. They're last, and need to be likelier than the others to show. */
export const LAST = ['check', 'present']
export const LAST_LEAST = 0.04

/** How much likelier than one that shows another has to be to take its place. */
export const KEEP = 0.03

/** One less likely than this doesn't show, even with room for it. */
export const LEAST = 0.02

/** What the block used last gets on top, and half of it the one before, since people go on with what they were doing. */
export const USED = 0.1

/** What the block of the selected thing itself gets on top, since people look for it first. */
export const OWN = 0.1
const OWN_BLOCKS: Record<TabbedSidebarKind, Record<string, string>> = {
  docx: { image: 'image', shape: 'image', equation: 'equation', cells: 'table', table: 'table', header: 'header-footer', footer: 'header-footer' },
  pptx: { image: 'object', shape: 'object', several: 'object', table: 'table', cells: 'table', chart: 'chart', video: 'chart', line: 'fill', equation: 'equation', text: 'text', caret: 'text' },
  xlsx: { pivot: 'pivot', sparkline: 'sparklines', table: 'sort-filter', filtered: 'sort-filter', link: 'link' },
}
export const ownBlock = (kind: TabbedSidebarKind, { sel, in: place, para }: Moment): string | undefined => OWN_BLOCKS[kind][sel] ?? (kind === 'pptx' ? undefined : (OWN_BLOCKS[kind][place] ?? (kind === 'xlsx' ? OWN_BLOCKS.xlsx[para] : undefined)))

/** Blocks people expect beside the main one get this on top. */
export const BESIDE = 0.06
export const BESIDE_MAIN: Partial<Record<TabbedSidebarKind, string>> = { docx: 'paragraph' }
