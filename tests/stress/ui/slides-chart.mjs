// The inspector reads series only for a single selected chart. Chart edits can
// leave every field in the frame list unchanged.
import assert from 'node:assert/strict'
import { resolve } from 'node:path'
import { launch, start, open, done } from './harness.mjs'

const { browser, page, logs } = await launch()
try {
  await start(page)
  await open(page, resolve(import.meta.dirname, '../samples/dark-pages.pptx'))
  const chart = page.locator('.sc-stage [data-id=chart]')
  await chart.waitFor()
  const id = await page.evaluate(() => {
    const e = window.__slides
    const frame = e.elements.find((el) => el.type === 'chart')
    if ('chart' in frame) throw Error('Frame list included chart data')
    const id = Number(frame.id)
    e.run({ cmd: 'selectFrames', ids: [id] })
    return id
  })
  const title = page.getByLabel('Chart title', { exact: true })
  const first = page.getByLabel('Value 1', { exact: true })
  assert.equal(await first.inputValue(), '1')
  await title.fill('Regional sales')
  await title.press('Enter')
  await chart.getByText('Regional sales').waitFor()
  await first.fill('42')
  await first.press('Enter')
  await page.waitForFunction((id) => window.__slides.chartInfo(0, id).series[0].values[0] === 42, id)
  assert.equal(await page.evaluate((id) => {
    const e = window.__slides
    const info = e.chartInfo(0, id)
    return info.title === 'Regional sales' && info === e.chartInfo(0, id)
  }, id), true)
  await page.evaluate(() => window.__slides.run({ cmd: 'undo' }))
  await page.waitForFunction(() => document.querySelector('input[aria-label="Value 1"]')?.value === '1')
  assert.equal(await title.inputValue(), 'Regional sales')
  console.log('ok chart title, value and undo update the inspector and slide')
} finally {
  await done(browser, logs)
}
