// Crash recovery with something still open: a workbook's cell, or a PDF's form field. What's already
// in the document is kept anyway, and the entry stays open. It’s open again after the crash with what
// was typed in it, which is never put in for the person.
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

  // A form field, on the first of four pages and on the last.
  const pdf = join(TMP, 'open-field.pdf')
  const kids = [3, 4, 5, 6]
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [7 0 R 8 0 R] /DA (/Helv 10 Tf 0 g) >> >>',
    `<< /Type /Pages /Kids [${kids.map((n) => `${n} 0 R`).join(' ')}] /Count 4 >>`,
    ...kids.map((n) => `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] ${n === 3 ? '/Annots [7 0 R]' : n === 6 ? '/Annots [8 0 R]' : ''} >>`),
    '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 700 272 720] /P 3 0 R /F 4 >>',
    '<< /Type /Annot /Subtype /Widget /FT /Tx /Ff 4096 /T (Remarks) /V (as it was) /Rect [72 100 272 160] /P 6 0 R /F 4 >>',
  ]
  let bytes = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = bytes.length
    bytes += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  bytes += `xref\n0 9\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 9 /Root 1 0 R >>\nstartxref\n${bytes.length}\n%%EOF\n`
  writeFileSync(pdf, bytes, 'latin1')
  await open(page, [pdf])
  const field = (name) => page.locator(`.view[data-active="true"] .form-field[aria-label="${name}"]`)
  /** The text of the field that has the keyboard, if it's this one. */
  const inOpen = (name) => page.evaluate((n) => (document.activeElement?.getAttribute('aria-label') === n ? document.activeElement.value : null), name)
  /** The PDF without what's still being typed. */
  const inPdf = () =>
    page.evaluate(async () => {
      const { useWorkspace, getEditor } = window.__workspace
      // None while an answer is on its way in.
      return new TextDecoder('latin1').decode(await getEditor(useWorkspace.getState().tabs[0].id).committedBytes?.())
    })
  await field('Name').waitFor({ timeout: 20_000 })
  await page.getByRole('button', { name: 'Rotate right', exact: true }).click()
  await field('Name').click()
  await page.keyboard.type('half')
  await page.waitForTimeout(2500)
  check('a PDF: the field keeps the keyboard', (await inOpen('Name')) === 'half')
  await crash()
  check('a PDF: the field is open again with what was typed', (await settled(() => inOpen('Name'), (t) => t === 'half')) === 'half', await inOpen('Name'))
  const kept = await inPdf()
  check('a PDF: which isn’t in it', !kept.includes('half'))
  check('a PDF: a page turned before that is still turned', /\/Rotate 90/.test(kept))
  await crash()
  check('a PDF: also after another crash', (await settled(() => inOpen('Name'), (t) => t === 'half')) === 'half', await inOpen('Name'))
  await page.keyboard.type(' more')
  await page.waitForTimeout(2000)
  await crash()
  check('a PDF: with what was typed since', (await settled(() => inOpen('Name'), (t) => t === 'half more')) === 'half more', await inOpen('Name'))
  await page.keyboard.press('Escape')
  check('a PDF: Escape drops it', (await field('Name').inputValue()) === '' && !(await inPdf()).includes('half'))
  await page.waitForTimeout(2000)
  await crash()
  await field('Name').waitFor({ timeout: 20_000 })
  await page.waitForTimeout(500)
  check('a PDF: and it stays dropped after a crash', (await field('Name').inputValue()) === '' && (await inOpen('Name')) === null)
  await field('Name').click()
  await page.keyboard.type('Ada')
  await page.waitForTimeout(2000)
  await crash()
  await settled(() => inOpen('Name'), (t) => t === 'Ada')
  await page.keyboard.press('Enter')
  check('a PDF: Enter puts in what came back', /\(Ada\)/.test(await settled(inPdf, (t) => t.includes('(Ada)'))))
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab(window.__workspace.useWorkspace.getState().tabs[0].id))
  await page.getByRole('button', { name: 'Don’t Save' }).click({ timeout: 5000 })
  await page.waitForFunction(() => !window.__workspace.useWorkspace.getState().tabs.length)

  // Nothing else was changed, and the field is pages away from where a PDF opens.
  await open(page, [pdf])
  await field('Name').waitFor({ timeout: 20_000 })
  await page.locator('.view[data-active="true"] .pdf-container').evaluate((el) => (el.scrollTop = el.scrollHeight))
  await field('Remarks').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.type(', then\nmore')
  await page.waitForTimeout(2000)
  await crash()
  const remarks = 'as it was, then\nmore'
  check('a PDF: a field further down is open again', (await settled(() => inOpen('Remarks'), (t) => t === remarks)) === remarks, await inOpen('Remarks'))
  check('a PDF: and in view', await field('Remarks').evaluate((el) => {
    const [a, b] = [el.getBoundingClientRect(), el.closest('.pdf-container').getBoundingClientRect()]
    return a.top >= b.top && a.bottom <= b.bottom
  }))
  await page.keyboard.type('!')
  await page.waitForTimeout(2000)
  await page.keyboard.press('Escape')
  await page.waitForTimeout(2000)
  await field('Remarks').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.type(', and new')
  await page.waitForTimeout(2000)
  await crash()
  const again = 'as it was, and new'
  check('a PDF: also when it was dropped and typed in again', (await settled(() => inOpen('Remarks'), (t) => t === again)) === again, await inOpen('Remarks'))
  // Scrolled away from, its page isn't there any more, but what's typed in it is.
  await page.locator('.view[data-active="true"] .pdf-container').evaluate((el) => (el.scrollTop = 0))
  await field('Remarks').waitFor({ state: 'detached' })
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().save())
  await page.waitForFunction((p) => window.__fake.files.has(p), pdf)
  const saved = await page.evaluate((p) => new TextDecoder('latin1').decode(window.__fake.files.get(p)), pdf)
  check('a PDF: saving puts it in from another page', saved.includes(again))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
