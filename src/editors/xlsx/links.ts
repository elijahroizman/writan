// Opening a cell's link (lib/linkAddress.ts says what may be).

import type { SheetsEngine } from '../../engine/sheets/engine'
import { kindFromPath } from '../../lib/kinds'
import { filePath, SCHEME } from '../../lib/linkAddress'
import { isTauri, openExternal, showMessage } from '../../lib/platform'
import { listOpenWorkbooks, subscribeOpenWorkbooks } from '../../links/excelLinks'
import { tabOpenedFrom, useWorkspace } from '../../state/workspace'

/** Goes to a place in a workbook, `Sheet2!A1` or a name. */
async function goTo(engine: SheetsEngine, place: string) {
  await engine.loadCommands()
  if (engine.disposed) return
  const [sheet, r0, c0, r1, c1] = engine.doc.findPlace(engine.state.sheet, place)
  if (sheet === undefined || engine.sheets[sheet].hidden) {
    await showMessage(sheet === undefined ? `“${place}” isn’t in this workbook.` : `“${engine.sheets[sheet].name}” is hidden. Show it first.`, 'Can’t open the link')
    return
  }
  engine.run({ cmd: 'select', sheet, anchor: [r1, c1], focus: [r0, c0] })
}

/** The workbook in a tab once it's read, or null when the tab closes before that. */
function workbookIn(tabId: string): Promise<SheetsEngine | null> {
  return new Promise((resolve) => {
    const look = () => {
      const engine = listOpenWorkbooks().find((w) => w.tabId === tabId)?.engine
      if (!engine && useWorkspace.getState().tabs.some((t) => t.id === tabId)) return
      stops.forEach((stop) => stop())
      resolve(engine ?? null)
    }
    const stops = [subscribeOpenWorkbooks(look), useWorkspace.subscribe(look)]
    look()
  })
}

/** Opens a cell's link: a place in the workbook, a web page or an email, or a file in a tab. */
export async function openCellLink(engine: SheetsEngine, address: string, book: string | null): Promise<void> {
  if (address.startsWith('#')) return goTo(engine, address.slice(1))
  const file = SCHEME.test(address) && !/^(file:|[a-z]:[\\/])/i.test(address) ? null : filePath(address, book)
  if (!file || !kindFromPath(file)) return openExternal(address)
  const beside = !/^([a-z]:)?[\\/]/i.test(file)
  if (!isTauri || (beside && (!book || book.startsWith('browser:')))) {
    await showMessage(isTauri ? 'It’s a file beside this workbook. Save the workbook first, so Writan knows where to look.' : 'It’s a file on a computer, which the browser can’t open.', 'Can’t open the link')
    return
  }
  await useWorkspace.getState().openPaths([file])
  const place = address.split('#')[1]
  const tab = place ? tabOpenedFrom(file) : undefined
  if (tab?.kind !== 'xlsx') return
  const opened = await workbookIn(tab.id)
  if (opened) await goTo(opened, place)
}
