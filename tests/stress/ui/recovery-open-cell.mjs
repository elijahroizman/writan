// Crash recovery with something still open: a workbook's cell, or a PDF's form field. What's already
// in the document is kept anyway, and the entry stays open. A cell is open again after the crash with
// what was typed in it, which is never put in for the person.
import { copyFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, settled, TMP } from './harness.mjs'

const file = join(TMP, 'open-cell.xlsx')
copyFileSync(resolve(import.meta.dirname, '../samples/S2-xlsx-css-font-names.xlsx'), file)
const { browser, page, logs } = await launch({
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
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
    await page.waitForTimeout(2500)
    check(`${kind}: the cell stays open`, (await page.locator('.sg-editor').inputValue()) === 'half typed')
    await crash()
    await page.waitForFunction(() => window.__sheets)
    const back = await settled(() => cell(at), (t) => t === 'entered')
    check(`${kind}: what was entered before it comes back`, back === 'entered', back)
    check(`${kind}: and what came while it was open`, (await cell(at + 5)) === 'meanwhile', await cell(at + 5))
    check(`${kind}: the cell is open again with what was typed`, (await typed()) === 'half typed', await typed())
    check(`${kind}: which isn’t in it`, (await cell(at + 1)) === was, await cell(at + 1))
    await crash()
    check(`${kind}: also after another crash`, (await settled(typed, (t) => t === 'half typed')) === 'half typed')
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
    await page.evaluate((row) => {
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

  // A form field that keeps the keyboard: what else was done in the PDF is kept.
  const pdf = join(TMP, 'open-field.pdf')
  const objects = ['<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DA (/Helv 10 Tf 0 g) >> >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>', '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 700 272 720] /P 3 0 R /F 4 >>']
  let bytes = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = bytes.length
    bytes += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  bytes += `xref\n0 5\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n${bytes.length}\n%%EOF\n`
  writeFileSync(pdf, bytes, 'latin1')
  await open(page, [pdf])
  const field = page.locator('.view[data-active="true"] .form-field[aria-label="Name"]')
  await field.waitFor({ timeout: 20_000 })
  await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
  await field.click()
  await page.keyboard.type('half')
  await page.waitForTimeout(2500)
  check('a PDF: the field keeps the keyboard', await page.evaluate(() => document.activeElement?.getAttribute('aria-label') === 'Name' && document.activeElement.value === 'half'))
  await crash()
  await field.waitFor({ timeout: 20_000 })
  const turned = await page.evaluate(async () => {
    const { useWorkspace, getEditor } = window.__workspace
    return /\/Rotate 90/.test(new TextDecoder('latin1').decode(await getEditor(useWorkspace.getState().tabs[0].id).getBytes()))
  })
  check('a PDF: a page turned before that is still turned after a crash', turned)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
