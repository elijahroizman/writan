// The layout check for a Word document: paragraphs split so one line sits alone on a page,
// headings with nothing in them, blank pages and large gaps, a few paragraphs in another font or
// size than the rest of their style, and fonts this computer lacks. Pages come from the engine's
// layout with the real fonts.

import type { WordEngine } from '../engine/word/engine'
import { grouped } from '../collab/agents/common'
import { missingFont, replacementFont } from './fonts'
import { type Problem } from './types'

interface Para {
  path: number[]
  text: string
  style?: string | null
}

interface Look {
  path: number[]
  chars: number
  fonts: [string | null, number][]
  sizes: [number | null, number][]
}

const same = (a: number[], b: number[]) => a.length === b.length && a.every((x, i) => x === b[i])
const HEADING = /^(heading \d+|title|subtitle)$/i
/** Text that shows: letters, digits, punctuation or a picture (U+FFFC). */
const hasContent = (t: string) => /[^\s\u200b\u00a0]/.test(t)
const clip = (t: string) => (t.length > 48 ? `“${t.slice(0, 47).trim()}…”` : `“${t.trim()}”`)

/** Paths here are the body's: leave a header, footer, note or text box being edited first. */
export function toBody(e: WordEngine) {
  if (e.state.headerFooter || e.state.note !== null || e.state.textBox) e.run({ cmd: 'exitHeaderFooter' })
}

function selectParagraph(e: WordEngine, p: Para) {
  toBody(e)
  e.run({ cmd: 'select', anchor: [p.path, 0], focus: [p.path, p.text.length] })
}

/** A page or column break typed into a paragraph: it's split across pages on purpose. */
const BREAK = /[\f\v]/

/** A blank page or a large gap on one, and its cause (crates/office-word/src/view/page_gaps.rs). */
interface PageGap {
  /** From 0. */
  page: number
  blank: boolean
  why: 'oddPage' | 'evenPage' | 'emptyParagraphs' | 'afterTable' | 'pageBreak' | 'pushedBreak' | 'sectionBreak' | 'newSection' | 'startsPage' | 'keepNext' | 'keepLines' | 'picture' | 'keptPicture' | 'tableRow'
  /** Where it is on the page, from its top. */
  top: number
  bottom: number
  /** The paragraph that explains it. */
  path: number[]
  count: number
  fixable: boolean
}

/** What's wrong, and what its button says. */
function gapSays(g: PageGap): [string, string] {
  const page = g.page + 1
  const empty = g.count === 1 ? 'an empty paragraph' : `${g.count} empty paragraphs`
  if (g.blank) {
    const blank = `Page ${page} is blank because`
    switch (g.why) {
      case 'oddPage':
      case 'evenPage':
        return [`${blank} the next section starts on an ${g.why === 'oddPage' ? 'odd' : 'even'} page.`, '']
      case 'afterTable':
        return [`${blank} the empty paragraph after the table didn’t fit on page ${page - 1}.`, 'Shrink the paragraph']
      case 'pageBreak':
        return [`${blank} of an extra page break.`, 'Remove the page break']
      case 'pushedBreak':
        return [`${blank} page ${page - 1} is full, so the page break after it landed here.`, 'Remove the blank page']
      case 'sectionBreak':
        return [`${blank} it has only a section break.`, 'Remove the blank page']
      case 'newSection':
        return [`${blank} the section break before it starts a new page.`, '']
      default:
        return [`${blank} it has only ${empty}.`, g.count === 1 ? 'Delete it' : 'Delete them']
    }
  }
  const early = `Page ${page} ends early because`
  switch (g.why) {
    case 'pageBreak':
      return [`${early} of a page break.`, '']
    case 'sectionBreak':
      return [`${early} of a section break.`, '']
    case 'startsPage':
      return [`${early} the next paragraph is set to start a new page.`, '']
    case 'keepNext':
      return [`${early} ${g.count === 1 ? 'a paragraph is' : `${g.count} paragraphs are`} set to “Keep with next”.`, 'Turn it off']
    case 'keepLines':
      return [`${early} the next paragraph is set to “Keep lines together”.`, 'Turn it off']
    case 'picture':
      return [`${early} the next picture doesn’t fit on it.`, '']
    case 'keptPicture':
      return [`${early} the next picture doesn’t fit on it with the text it stays with.`, '']
    case 'tableRow':
      return [`${early} the next table row doesn’t fit on it.`, '']
    default:
      return [`Page ${page} has a large gap because of ${empty}.`, '']
  }
}

/** The blank pages and large gaps. None until `loadCommands` is done. */
function pageGaps(e: WordEngine): { gap: PageGap; problem: Problem }[] {
  return (JSON.parse(e.doc.pageGaps() ?? '[]') as PageGap[]).map((gap) => {
    const [text, fix] = gapSays(gap)
    const kind = gap.blank ? 'blank-page' : 'large-gap'
    const problem: Problem = {
      id: `${kind}:${gap.page + 1}`,
      kind,
      where: `Page ${gap.page + 1}`,
      text,
      fix: gap.fixable ? fix : undefined,
      place: { paragraph: gap.path },
      apply: gap.fixable
        ? () => {
            toBody(e)
            e.run({ cmd: 'closeGap', page: gap.page })
          }
        : undefined,
    }
    return { gap, problem }
  })
}

/** The blank page or large gap at a point on a page (from 0), for a right-click there. */
export function gapAt(e: WordEngine, at: { page: number; y: number }): Problem | undefined {
  return pageGaps(e).find(({ gap }) => gap.page === at.page && at.y >= gap.top && at.y <= gap.bottom)?.problem
}

export function checkWord(e: WordEngine): Problem[] {
  const problems: Problem[] = []
  const paras = JSON.parse(e.doc.paragraphs()) as Para[]
  const number = (path: number[]) => paras.findIndex((p) => same(p.path, path)) + 1

  // Headings with nothing in them still show in the outline and take up space.
  paras.forEach((p, n) => {
    if (!p.style || !HEADING.test(p.style) || hasContent(p.text)) return
    const topLevel = p.path.length === 1
    problems.push({
      id: `empty-heading:${n + 1}`,
      kind: 'empty-heading',
      where: `Paragraph ${n + 1}`,
      text: `This ${p.style} heading is empty. It still takes up room on the page and shows in the outline.`,
      fix: topLevel && paras.length > 1 ? 'Delete it' : undefined,
      place: { paragraph: p.path },
      apply:
        topLevel && paras.length > 1
          ? () => {
              toBody(e)
              e.run({ cmd: 'deleteBlocks', container: [], from: p.path[0], to: p.path[0] })
            }
          : undefined,
    })
  })

  // A paragraph's first line alone at the bottom of a page, or its last alone at the top.
  for (const split of JSON.parse(e.doc.splitParagraphs()) as { path: number[]; pages: [number, number][]; fits: boolean }[]) {
    const n = number(split.path)
    const p = paras[n - 1]
    if (!p || split.path.length !== 1 || BREAK.test(p.text)) continue
    const first = split.pages[0]
    const last = split.pages[split.pages.length - 1]
    // Moving the whole paragraph to the next page only helps one that fits on a page.
    const movable = split.pages.length === 2 && split.fits
    const apply = movable
      ? () => {
          toBody(e)
          e.run({ cmd: 'select', anchor: [p.path, 0], focus: [p.path, 0] })
          e.run({ cmd: 'pageBreak' })
        }
      : undefined
    if (first[1] === 1) {
      problems.push({
        id: `orphan:${n}`,
        kind: 'orphan',
        where: `Page ${first[0] + 1}`,
        text: `The first line of paragraph ${n}, ${clip(p.text)}, is alone at the bottom of page ${first[0] + 1}.`,
        fix: movable ? 'Start it on the next page' : undefined,
        place: { paragraph: p.path },
        apply,
      })
    } else if (last[1] === 1) {
      problems.push({
        id: `widow:${n}`,
        kind: 'widow',
        where: `Page ${last[0] + 1}`,
        text: `The last line of paragraph ${n}, ${clip(p.text)}, is alone at the top of page ${last[0] + 1}.`,
        fix: movable ? 'Start it on the next page' : undefined,
        place: { paragraph: p.path },
        apply,
      })
    }
  }

  problems.push(...pageGaps(e).map(({ problem }) => problem))

  // A few paragraphs in a font or size the rest of their style doesn't use.
  const looks = JSON.parse(e.doc.directLooks()) as Look[]
  const styleOf = (path: number[]) => paras.find((p) => same(p.path, path))?.style ?? 'Normal'
  const byStyle = new Map<string, Look[]>()
  for (const look of looks) {
    if (look.path.length !== 1) continue
    const style = styleOf(look.path)
    if (HEADING.test(style)) continue
    byStyle.set(style, [...(byStyle.get(style) ?? []), look])
  }
  for (const [style, group] of byStyle) {
    if (group.length < 3) continue
    for (const what of ['fonts', 'sizes'] as const) {
      const total = new Map<string, number>()
      let all = 0
      for (const look of group) {
        for (const [v, n] of look[what]) {
          total.set(String(v), (total.get(String(v)) ?? 0) + n)
          all += n
        }
      }
      const [main, count] = [...total.entries()].sort((a, b) => b[1] - a[1])[0] ?? ['', 0]
      if (count < all * 0.75) continue
      for (const look of group) {
        const [mostly, n] = [...look[what]].sort((a, b) => b[1] - a[1])[0]
        if (String(mostly) === main || n < look.chars * 0.5 || mostly === null) continue
        const at = number(look.path)
        const p = paras[at - 1]
        if (!p) continue
        const value = what === 'fonts' ? String(mostly) : `${(mostly as number) / 100} pt`
        const target = main === 'null' ? null : what === 'fonts' ? main : Number(main)
        const fixed = () => {
          selectParagraph(e, p)
          // No font or size of its own (`""`, 0) gives it its style's, like the rest.
          if (what === 'fonts') e.run({ cmd: 'font', family: target === null ? '' : (target as string) })
          else e.run({ cmd: 'size', halfPoints: target === null ? 0 : Math.round((target as number) / 50) })
        }
        problems.push({
          id: `${what === 'fonts' ? 'mixed-font' : 'mixed-size'}:${at}`,
          kind: what === 'fonts' ? 'mixed-font' : 'mixed-size',
          where: `Paragraph ${at}`,
          text: `Paragraph ${at} is in ${value}, and the rest of the ${style} text is in ${target === null ? `its style’s ${what === 'fonts' ? 'font' : 'size'}` : what === 'fonts' ? target : `${(target as number) / 100} pt`}.`,
          fix: target === null ? 'Match the rest' : `Use ${what === 'fonts' ? target : `${(target as number) / 100} pt`}`,
          place: { paragraph: p.path },
          apply: fixed,
        })
      }
    }
  }

  // Fonts this computer doesn't have.
  for (const family of JSON.parse(e.doc.documentFonts()) as string[]) {
    if (family.startsWith('+') || !missingFont(family)) continue
    const users = looks.filter((l) => l.fonts.some(([f]) => f === family))
    const to = replacementFont(family)
    const first = users[0]
    problems.push({
      id: `missing-font:${family}`,
      kind: 'missing-font',
      where: first ? `Paragraph ${number(first.path)}` : 'The document',
      text: `${family} isn’t on this computer, so its text shows in another font here and may break into lines differently.`,
      fix: users.length ? `Use ${to}` : undefined,
      place: { paragraph: first?.path ?? [0] },
      apply: users.length
        ? () =>
            grouped(e, () => {
              for (const l of users) {
                const p = paras[number(l.path) - 1]
                if (!p) continue
                selectParagraph(e, p)
                e.run({ cmd: 'font', family: to })
              }
            })
        : undefined,
    })
  }
  return problems
}
