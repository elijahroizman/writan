// The consented rendering report: opening the dialog sends nothing, cancelling sends nothing,
// and only Send produces one zip with the document, its screenshot and the small metadata file.
// Run against a VITE_TEST_HOOKS build with `WRITAN_URL=http://localhost:4173/ node tests/stress/ui/render-report.mjs`.
import assert from 'node:assert/strict'
import JSZip from 'jszip'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { check, done, launch, open, start } from './harness.mjs'

const path = resolve(import.meta.dirname, '../samples/S1-markdown-latin1.md')
const original = readFileSync(path)

function recordReports() {
  window.sentReports = []
  window.__renderReportTest = {
    send: (zip) => {
      window.sentReports.push([...zip])
      return { number: 42, duplicate: false }
    },
  }
}

async function openDialog(page, { allowError = false } = {}) {
  await page.keyboard.press('Control+k')
  const palette = page.locator('.palette')
  await palette.waitFor()
  await page.keyboard.insertText('looks wrong')
  // The first open waits for the palette's chunk. Text typed as soon as the palette shows goes into it, not the document.
  assert.equal(await palette.locator('.palette-input').inputValue(), 'looks wrong', 'the palette input takes typing as soon as it shows')
  await palette.getByText('This document looks wrong…', { exact: true }).click()
  await page.locator('.render-report-dialog').waitFor()
  await page.getByRole('button', { name: /^(Send report|Try again)$/ }).waitFor({ state: 'visible' })
  // The Send button is visible while disabled; the preview means capture and its cleanup finished.
  const preview = page.locator('.render-report-preview img')
  const error = page.locator('.render-report-dialog [role="alert"]')
  await preview.or(error).waitFor()
  if (!allowError) assert.equal(await error.count(), 0, (await error.allTextContents()).join('\n'))
}

const sent = (page) => page.evaluate(() => window.sentReports.length)

const { browser, page, logs } = await launch({ scale: 2, init: recordReports, viewport: { width: 1400, height: 1000 } })
try {
  await start(page)
  await open(page, path)
  await page.waitForFunction(() => {
    const w = window.__workspace
    return !!w.getEditor(w.useWorkspace.getState().activeId)
  })
  await page.evaluate(() => {
    const w = window.__workspace
    const id = w.useWorkspace.getState().activeId
    w.getEditor(id)?.viewMode?.('write')
  })
  await page.locator('.view[data-active=true] .cm-content').waitFor()

  await page.evaluate(() => {
    const w = window.__workspace
    const id = w.useWorkspace.getState().activeId
    const editor = w.getEditor(id)
    const original = editor.getBytes.bind(editor)
    let calls = 0
    editor.getBytes = async () => {
      calls += 1
      if (calls === 1) throw new Error('The document bytes could not be read.')
      return original()
    }
  })

  await openDialog(page, { allowError: true })
  assert.equal(await sent(page), 0, 'a failed preparation sends nothing')
  const preparationError = page.locator('.render-report-dialog [role="alert"]')
  await preparationError.waitFor()
  assert.ok((await preparationError.textContent()).includes('The document bytes could not be read.'), 'the preparation failure is shown')
  await page.getByRole('button', { name: 'Try again' }).click()
  await page.locator('.render-report-preview img').waitFor()
  assert.equal(await page.locator('.render-report-dialog [role="alert"]').count(), 0, 'retry clears the preparation failure')
  assert.equal(await sent(page), 0, 'retrying preparation sends nothing')
  check('try again after a preparation failure prepares the preview', true)

  assert.equal(await sent(page), 0, 'opening and preparing the dialog sends nothing')
  const facts = await page.locator('.render-report-facts').textContent()
  assert.ok(facts.includes('Exactly what will be sent'))
  assert.ok(facts.includes('S1-markdown-latin1.md'), 'dialog names the document file itself')
  assert.ok(facts.includes('privately to Writan’s developer') && facts.includes('deleted after 30 days'), 'dialog says the report is private and deleted after 30 days')
  assert.ok(!/\bpublic\b|GitHub/i.test(facts), 'dialog no longer says the report becomes public')
  assert.ok(!facts.includes(import.meta.dirname), 'dialog does not show or promise a folder path')
  const preview = await page.locator('.render-report-preview img').getAttribute('src')
  assert.ok(preview.startsWith('data:image/png'), 'the exact screenshot preview is shown')
  check('dialog prepares a local preview without sending', true)

  await page.getByRole('button', { name: 'Cancel' }).click()
  assert.equal(await sent(page), 0, 'cancel sends nothing')
  check('cancel sends nothing', true)

  await openDialog(page)
  await page.locator('.render-report-note').fill('The heading overlaps the table.')
  await page.getByRole('button', { name: 'Send report' }).click()
  await page.locator('.render-report-sent').waitFor()
  assert.equal(await sent(page), 1, 'only explicit Send uploads')
  const packed = await page.evaluate(() => window.sentReports[0])
  const zip = await JSZip.loadAsync(Uint8Array.from(packed))
  const names = Object.keys(zip.files).sort()
  assert.deepEqual(names, ['document.md', 'report.json', 'screenshot.png'])
  const metadata = JSON.parse(await zip.file('report.json').async('string'))
  assert.equal(metadata.purpose, 'rendering-report')
  assert.equal(metadata.fileName, 'S1-markdown-latin1.md')
  assert.equal(metadata.kind, 'md')
  assert.equal(metadata.note, 'The heading overlaps the table.')
  assert.equal(metadata.documentBytes, original.length)
  assert.equal(typeof metadata.appVersion, 'string')
  assert.equal(typeof metadata.platform, 'string')
  assert.equal(typeof metadata.screenshot.width, 'number')
  assert.ok(!JSON.stringify(metadata).includes(import.meta.dirname), 'no path in metadata')
  assert.ok(Buffer.from(await zip.file('document.md').async('uint8array')).equals(original), 'zip carries the exact document bytes')
  const png = await zip.file('screenshot.png').async('uint8array')
  assert.deepEqual([...png.slice(0, 8)], [137, 80, 78, 71, 13, 10, 26, 10])
  // The webview's own screenshot, cropped to the document at the screen's scale.
  assert.ok((await page.evaluate(() => window.__fake.snapshots)) >= 1, 'the report uses the webview’s screenshot')
  const viewWidth = await page.evaluate(() => document.querySelector('.views [data-report-tab]').getBoundingClientRect().width)
  assert.ok(Math.abs(metadata.screenshot.width - viewWidth * 2) <= 2, `the screenshot is the document view at 2x: ${metadata.screenshot.width} for ${viewWidth}`)
  const sentText = await page.locator('.render-report-sent').textContent()
  assert.ok(!sentText.includes('—') && !sentText.includes('00000000'), 'sent message has no em dash or report code')
  assert.ok(sentText.includes('privately') && sentText.includes('deleted after 30 days'), 'sent state says where the report went')
  assert.ok(!/\bpublic\b|GitHub|issue/i.test(sentText), 'sent state has no public issue or link')
  check('send once uploads exact document, screenshot and minimal metadata', true)

  // A workbook's selection uses color-mix(), which a screenshot shows like any other color.
  await page.getByRole('button', { name: 'Done' }).click()
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name: /New workbook/ }).first().click()
  await page.waitForFunction(() => window.__sheets)
  await page.locator('.view[data-active=true] .sg-sel').waitFor()
  await openDialog(page)
  assert.equal(await sent(page), 1, 'preparing a workbook report sends nothing')
  check('a workbook with a selected cell prepares its report preview', true)
  // The dialog is hidden only while the screenshot is taken.
  assert.equal(await page.locator('.render-report-dialog').evaluate((el) => getComputedStyle(el).visibility), 'visible', 'the dialog shows again after the screenshot')
  await page.getByRole('button', { name: 'Cancel' }).click()
  assert.equal(await sent(page), 1, 'cancelling the workbook report sends nothing')
} finally {
  await done(browser, logs)
}
