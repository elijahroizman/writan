// Menus and questions are the system's own in the app (src/lib/systemMenu.ts, src/lib/dialogs.ts). Here
// a stand-in for the system says what it was asked to show and picks from it. Without one, as in every
// other test, Writan draws them. Also what Excel's, PowerPoint's and Word's right-click menus offer.
import { join } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const sample = (name) => join(import.meta.dirname, '../samples', name)
const view = '.view[data-active="true"]'

/** The app's side: each menu and question is kept in `__system`, and `pick` and `answer` say what to choose. */
function system() {
  const real = window.__TAURI_INTERNALS__.invoke
  const s = (window.__system = { menus: [], boxes: [], pick: null, answer: null, pastes: 0 })
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'popup_menu') {
      s.menus.push(args.items)
      const at = args.items.findIndex((i) => i.label === s.pick)
      s.pick = null
      if (at >= 0) window.__menuPicked(at)
      return { shown: true }
    }
    if (cmd === 'has_message_box') return true
    if (cmd === 'message_box') {
      s.boxes.push(args.request)
      return { value: s.answer ?? args.request.cancelValue }
    }
    if (cmd === 'paste_here') return !!++s.pastes
    return real(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch()
await page.addInitScript(system)
const menus = () => page.evaluate(() => window.__system.menus.length)
/** Right-clicks a place, picks `label` if given, and gives what the menu had. */
async function rightClick(x, y, label = null) {
  const before = await menus()
  await page.evaluate((pick) => (window.__system.pick = pick), label)
  await page.mouse.click(x, y, { button: 'right' })
  await page.waitForFunction((n) => window.__system.menus.length > n, before)
  await page.waitForTimeout(150)
  return page.evaluate(() => window.__system.menus.at(-1))
}
const names = (items) => items.map((i) => i.label)
const middle = async (locator) => {
  const b = await locator.boundingBox()
  return [b.x + b.width / 2, b.y + b.height / 2]
}

try {
  await start(page)

  // ── Excel: a row's heading has nothing for columns, which would all be picked
  await open(page, sample('L1-layout-check.xlsx'))
  await page.waitForFunction(() => !!window.__sheets)
  const grid = page.locator(`${view} .sg-rowhead`)
  await grid.first().waitFor()
  const cells = () => page.evaluate(() => Array.from({ length: 8 }, (_, r) => JSON.parse(window.__sheets.doc.cell(window.__sheets.state.sheet, r, 0)).display))
  const before = await cells()
  await page.mouse.click(...(await middle(grid.nth(1))))
  await page.keyboard.down('Shift')
  await page.mouse.click(...(await middle(grid.nth(3))))
  await page.keyboard.up('Shift')
  const rows = await rightClick(...(await middle(grid.nth(2))), 'Insert 3 rows above')
  check('a row heading’s menu is the system’s, and only about rows', names(rows).includes('Delete rows') && !names(rows).some((n) => /column|Merge/.test(n)), names(rows).join(', '))
  check('it has keys the system can show', rows.find((i) => i.label === 'Copy').keys === 'CmdOrCtrl+C', JSON.stringify(rows.find((i) => i.label === 'Copy')))
  check('Writan draws none of its own', (await page.locator('.menu').count()) === 0)
  await page.waitForFunction((was) => JSON.parse(window.__sheets.doc.cell(window.__sheets.state.sheet, 4, 0)).display === was, before[1])
  check('three rows selected make three new ones', JSON.stringify((await cells()).slice(0, 5)) === JSON.stringify([before[0], '', '', '', before[1]]), JSON.stringify(await cells()))
  const column = await rightClick(...(await middle(page.locator(`${view} .sg-colhead`).nth(1))))
  check('a column heading’s menu is only about columns', names(column).includes('Delete column') && !names(column).some((n) => /row|Merge/.test(n)), names(column).join(', '))

  // ── PowerPoint: in text, the menu is for the text, not its box
  await open(page, sample('L1-layout-check.pptx'))
  await page.waitForFunction(() => !!window.__slides?.elements?.length)
  const box = await page.evaluate(() => {
    const e = window.__slides
    const el = e.elements.find((x) => x.text?.trim().length > 3)
    e.run({ cmd: 'beginEdit', id: Number(el.id), x: null, y: null })
    e.run({ cmd: 'selectAllText' })
    return { count: e.elements.length, text: el.text }
  })
  const selected = page.locator(`${view} .sc-text-sel`).first()
  await selected.waitFor()
  const text = await rightClick(...(await middle(selected)), 'Cut')
  check('in text, there’s nothing about the box', !names(text).some((n) => /front|back|Delete|Duplicate|Group/i.test(n)), names(text).join(', '))
  check('Paste is always there', names(text).includes('Paste'), names(text).join(', '))
  const left = await page.evaluate(() => ({ count: window.__slides.elements.length, text: window.__slides.elements.map((x) => x.text ?? '') }))
  check('Cut takes the text and leaves the box', left.count === box.count && !left.text.includes(box.text), JSON.stringify(left))

  // ── Word: the clipboard, links and comments, and Paste as the keys do it
  await open(page, sample('L1-layout-check.docx'))
  await page.waitForFunction(() => !!window.__docxEditor)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'selectAll' }))
  const marked = page.locator(`${view} .wp-sel`).first()
  await marked.waitFor()
  const word = await rightClick(...(await middle(marked)), 'Paste')
  check('Word’s menu has the clipboard, a link and a comment', ['Cut', 'Copy', 'Paste', 'Add link', 'Add comment'].every((n) => names(word).includes(n)), names(word).join(', '))
  check('Paste is the web view’s own, with everything on the clipboard', (await page.evaluate(() => window.__system.pastes)) === 1)
  check('the text stays selected', await page.evaluate(() => window.__docxEditor.state.hasSelection))

  // ── Questions: the system gets what's dangerous and what Escape answers
  // One without a file, which closing has to ask about.
  await page.evaluate(() => {
    window.__docxEditor = undefined
    window.__workspace.useWorkspace.getState().newDocument('docx')
  })
  await page.waitForFunction(() => !!window.__docxEditor)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'insertText', text: 'KEPT' }))
  const ask = () => page.evaluate(() => {
    const { activeId, closeTab } = window.__workspace.useWorkspace.getState()
    void closeTab(activeId)
  })
  const tabs = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)
  const open3 = await tabs()
  await ask()
  await page.waitForFunction(() => window.__system.boxes.length > 0)
  await page.waitForTimeout(200)
  const question = await page.evaluate(() => window.__system.boxes.at(-1))
  check('closing with changes asks in the system’s box', /save the changes/.test(question.title) && question.buttons.find((b) => b.value === 'discard').danger && question.cancelValue === 'cancel', JSON.stringify(question))
  check('Cancel keeps the document open', (await tabs()) === open3 && (await page.locator('.dialog').count()) === 0)
  await page.evaluate(() => (window.__system.answer = 'discard'))
  await ask()
  await page.waitForFunction((n) => window.__workspace.useWorkspace.getState().tabs.length < n, open3)
  check('Don’t save closes it', true)
} catch (err) {
  check('run finished', false, String(err.stack).slice(0, 500))
}
await done(browser, logs)
