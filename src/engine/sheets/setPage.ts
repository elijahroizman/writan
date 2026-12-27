// Changing a sheet's page setup, for the inspector and for AI agents.

import { letterPaper } from '../../lib/region'
import { printHost } from '../host'
import type { SheetsEngine } from './engine'
import { asPrinted, fullPatch, layoutSheet, ownBreaks, type PagePatch, type PageSetup } from './pages'

/** Whether this computer's usual paper is US Letter, once `paperKnown` settles. */
let letter = false
export const paperKnown = letterPaper().then((is) => (letter = is))

/** A sheet's page setup, with what it prints at where the file doesn't say. */
export function printedSetup(engine: SheetsEngine, sheet: number): PageSetup {
  const setup = engine.pageSetup(sheet)
  return setup.own && !setup.fit ? setup : asPrinted(engine.geometryOf(sheet), engine.printRanges(sheet, printHost), setup, letter)
}

/** The rows and columns a sheet's pages end before of themselves, or null when it doesn't show them. */
export function pageEnds(engine: SheetsEngine, sheet: number): { rows: number[]; cols: number[] } | null {
  const setup = engine.pageSetup(sheet)
  if (!setup.showBreaks) return null
  const g = engine.geometryOf(sheet)
  return ownBreaks(layoutSheet(g, engine.printRanges(sheet, printHost), setup, letter), setup, g)
}

/** Changes what `patch` says and nothing else about how a sheet prints. Says why when it can't. */
export function changePage(engine: SheetsEngine, sheet: number, patch: PagePatch, printed = printedSetup(engine, sheet)): string | null {
  const out = engine.run<{ error?: string } | null>({ cmd: 'pageSetup', sheet, patch: fullPatch(printed, patch) })
  return out?.error ?? null
}
