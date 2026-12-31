// Crash recovery with something still open: a workbook's cell, or a PDF's form field. What's already
// in the document is kept anyway, and the entry stays open. It’s open again after the crash with what
// was typed in it, which is never put in for the person.
import { copyFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, settled, TMP } from './harness.mjs'

const file = join(TMP, 'open-cell.xlsx')
copyFileSync(resolve(import.meta.dirname, '../samples/S2-xlsx-css-font-names.xlsx'), file)
const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } }))
    if (!sessionStorage.getItem('full')) return
    const put = IDBObjectStore.prototype.put
    IDBObjectStore.prototype.put = function (...args) {
      if (this.name === 'docs') throw new DOMException('Data cannot be cloned, out of memory.', 'DataCloneError')
      return put.apply(this, args)
    }
  },
})
const crash = async () => {
  await page.reload()
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length === 1)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().activate(window.__workspace.useWorkspace.getState().tabs[0].id))
}
const typed = () => page.locator('.sg-editor').inputValue({ timeout: 5000 }).catch(() => null)
const cell = (row) => page.evaluate((r) => JSON.parse(window.__sheets.doc.cell(0, r, 0)).display, row)

try {
  await start(page)
  for (const kind of ['a new workbook', 'a file']) {
    if (kind === 'a file') await open(page, [file])
    else await page.getByRole('button', { name: /New workbook/ }).first().click()
    await page.waitForFunction(() => window.__sheets)
    // One goes in right before the next is opened, and another while it's open (someone else's, say).
    await page.locator('.sg-body').click({ position: { x: 30, y: 90 } })
    await page.keyboard.type('entered')
    await page.keyboard.press('Enter')
    const at = await page.evaluate(() => window.__sheets.state.focus[0] - 1)
    const was = await cell(at + 1)
    await page.keyboard.type('half typed')
    await page.evaluate((row) => window.__sheets.run({ cmd: 'input', sheet: 0, row, col: 0, text: 'meanwhile' }), at + 5)
    // So much of it that everything is copied anew, which mustn't leave the open cell behind.
    await page.evaluate((row) => {
      for (let i = 0; i < 20; i++) window.__sheets.run({ cmd: 'input', sheet: 0, row: row + i, col: 3, text: 'x'.repeat(30_000) })
    }, at + 6)
    await page.waitForTimeout(2500)
    check(`${kind}: the cell stays open`, (await page.locator('.sg-editor').inputValue()) === 'half typed')
    await crash()
    await page.waitForFunction(() => window.__sheets)
    const back = await settled(() => cell(at), (t) => t === 'entered')
    check(`${kind}: what was entered before it comes back`, back === 'entered', back)
    check(`${kind}: and what came while it was open`, (await cell(at + 5)) === 'meanwhile', await cell(at + 5))
    check(`${kind}: the cell is open again with what was typed`, (await typed()) === 'half typed', await typed())
    check(`${kind}: which isn’t in it`, (await cell(at + 1)) === was, await cell(at + 1))
    await page.locator('.sg-editor').press('End')
    await page.keyboard.type(' more')
    await page.waitForTimeout(2000)
    await crash()
    check(`${kind}: with what was typed since`, (await settled(typed, (t) => t === 'half typed more')) === 'half typed more', await typed())
    await page.locator('.sg-editor').press('Escape')
    await page.waitForTimeout(2000)
    await crash()
    await page.waitForFunction(() => window.__sheets)
    await page.waitForTimeout(500)
    check(`${kind}: not once it was dropped`, !(await page.locator('.sg-editor').count()) && (await cell(at + 1)) === was && (await cell(at)) === 'entered')
    // One the cell's validation stops: it can't be put in, and is kept all the same.
    await page.evaluate(async (row) => {
      await window.__sheets.loadCommands()
      window.__sheets.run({ cmd: 'setValidation', sheet: 0, range: { r0: row, c0: 0, r1: row, c1: 0 }, rule: { kind: 'whole', operator: 'between', value1: '1', value2: '9', allowBlank: true, dropdown: true, promptTitle: '', prompt: '', showError: true, errorStyle: 'stop', errorTitle: '', error: '' } })
      window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [row, 0], focus: [row, 0] })
    }, at + 2)
    await page.locator('.sg-body').focus().catch(() => {})
    await page.keyboard.type('not a number')
    const half = await typed()
    await page.waitForTimeout(2000)
    await crash()
    check(`${kind}: a value its cell doesn’t allow is back in the open cell`, half === 'not a number' && (await settled(typed, (t) => t === half)) === half && (await cell(at + 2)) === '', `${half} ${await typed()}`)
    await page.locator('.sg-editor').fill('5')
    await page.locator('.sg-editor').press('Enter')
    check(`${kind}: and Enter puts in one it does`, (await cell(at + 2)) === '5', await cell(at + 2))
    await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab(window.__workspace.useWorkspace.getState().tabs[0].id))
    await page.getByRole('button', { name: 'Don’t Save' }).click({ timeout: 5000 })
    await page.waitForFunction(() => !window.__workspace.useWorkspace.getState().tabs.length)
  }

  // In a workbook with a password, with nothing else unsaved. Writan crashes again while the password is asked for, at a
  // launch that keeps what's stored under the tab's new name, and at one that can't.
  const locked = join(TMP, 'open-cell-password.xlsx')
  copyFileSync(resolve(import.meta.dirname, '../samples/S2-password.xlsx'), locked)
  const password = page.locator('.view[data-active="true"]').getByLabel('Password', { exact: true })
  const unlock = async () => {
    await password.fill('user')
    await page.getByRole('button', { name: 'Unlock' }).click()
    await page.waitForFunction(() => window.__sheets)
  }
  await open(page, [locked])
  await unlock()
  await page.evaluate(() => window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [20, 2], focus: [20, 2] }))
  await page.locator('.view[data-active="true"] .sg-input').focus()
  await page.keyboard.type('half typed')
  await page.waitForTimeout(2000)
  for (const [launch, full] of [['a launch', ''], ['one that runs out of memory', '1']]) {
    await page.evaluate((full) => sessionStorage.setItem('full', full), full)
    await crash()
    await password.waitFor()
    await page.waitForTimeout(1500)
    await page.evaluate(() => sessionStorage.removeItem('full'))
    await crash()
    const asked = await password.waitFor({ timeout: 5000 }).then(() => true, () => false)
    if (asked) await unlock()
    check(`with a password: a crash while ${launch} asks for it leaves the cell as it was`, (await settled(typed, (t) => t === 'half typed')) === 'half typed', String(await typed()))
  }

} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
