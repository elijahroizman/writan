// The layout check: what's wrong with how a document is laid out, with a fix for each problem
// that has one. It measures with the real fonts and Writan's own layout engine. The sidebar's
// Check block (CheckSection.tsx) and the MCP tools check_document and fix_problem
// (collab/agents/check.ts) call these.

import type { SheetsEngine } from '../engine/sheets/engine'
import type { SlidesEngine } from '../engine/slides/engine'
import type { WordEngine } from '../engine/word/engine'
import { checkSheets } from './sheets'
import { checkSlides } from './slides'
import type { Problem } from './types'
import { checkWord } from './word'

export type Checked = { kind: 'pptx'; engine: SlidesEngine } | { kind: 'docx'; engine: WordEngine } | { kind: 'xlsx'; engine: SheetsEngine }

/** Loads the code the check needs for a document: without it, blank pages and large gaps in Word aren't listed. */
export const checkReady = (d: Checked): Promise<void> => (d.kind === 'docx' && !d.engine.commandsHere ? d.engine.loadCommands() : Promise.resolve())

export function checkDocument(d: Checked): Problem[] {
  if (d.kind === 'pptx') return checkSlides(d.engine)
  if (d.kind === 'docx') return checkWord(d.engine)
  return checkSheets(d.engine)
}

/**
 * Fixes the problem with `id`, found by checking the document as it is now, and only if it still
 * says `text` when that's given. False when it isn't there any more or has no fix.
 */
export function fixProblem(d: Checked, id: string, text?: string): boolean {
  const p = checkDocument(d).find((x) => x.id === id && (text === undefined || x.text === text))
  if (!p?.apply) return false
  p.apply()
  return true
}

/** Shows the problem: its slide, paragraph or cell, selected. */
export function selectProblem(d: Checked, p: Problem) {
  const at = p.place
  if (d.kind === 'pptx' && 'slide' in at) {
    const e = d.engine
    if (e.state.active !== at.slide) e.run({ cmd: 'setActive', index: at.slide })
    if (e.state.editing) e.run({ cmd: 'endEdit' })
    e.run({ cmd: 'selectFrames', ids: at.shape ? [Number(at.shape)] : [] })
  } else if (d.kind === 'docx' && 'paragraph' in at) {
    // The path is the body's, not the header's or a note's being edited.
    if (d.engine.state.headerFooter || d.engine.state.note !== null) d.engine.run({ cmd: 'exitHeaderFooter' })
    d.engine.run({ cmd: 'goTo', path: at.paragraph })
  } else if (d.kind === 'xlsx' && 'sheet' in at) {
    d.engine.run({ cmd: 'select', sheet: at.sheet, anchor: [at.row, at.col], focus: [at.row, at.col] })
  }
}

export { type Problem } from './types'
