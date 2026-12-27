// Links on cells: making one from what was typed, and opening one (lib/linkAddress.ts says what may be).

import type { SheetsEngine } from '../../engine/sheets/engine'
import { kindFromPath } from '../../lib/kinds'
import { filePath, linkAddress, SCHEME } from '../../lib/linkAddress'
import { isTauri, openExternal, showMessage } from '../../lib/platform'
import { useWorkspace } from '../../state/workspace'

/** The address a link gets for what was typed, or null for one Writan wouldn't open. */
export const addressFor = (typed: string, engine: SheetsEngine) => linkAddress(typed, (text) => engine.doc.findPlace(engine.state.sheet, text).length > 0)

/** Opens a cell's link: a place in the workbook, a web page or an email, or a file in a tab. */
export async function openCellLink(engine: SheetsEngine, address: string, book: string | null): Promise<void> {
  if (address.startsWith('#')) {
    const [sheet, r0, c0, r1, c1] = engine.doc.findPlace(engine.state.sheet, address)
    if (sheet === undefined || engine.sheets[sheet].hidden) {
      await showMessage(sheet === undefined ? `“${address.slice(1)}” isn’t in this workbook.` : `“${engine.sheets[sheet].name}” is hidden. Show it first.`, 'Can’t open the link')
      return
    }
    engine.run({ cmd: 'select', sheet, anchor: [r1, c1], focus: [r0, c0] })
    return
  }
  const file = SCHEME.test(address) && !/^(file:|[a-z]:[\\/])/i.test(address) ? null : filePath(address, book)
  if (!file || !kindFromPath(file)) return openExternal(address)
  const beside = !/^([a-z]:)?[\\/]/i.test(file)
  if (!isTauri || (beside && (!book || book.startsWith('browser:')))) {
    await showMessage(isTauri ? 'It’s a file beside this workbook. Save the workbook first, so Writan knows where to look.' : 'It’s a file on a computer, which the browser can’t open.', 'Can’t open the link')
    return
  }
  await useWorkspace.getState().openPaths([file])
}
