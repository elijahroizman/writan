// A page PDFium can't draw (a picture too big for its memory) says so instead of looking empty, and
// the message goes when the page is drawn after all.
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, TMP } from './harness.mjs'

mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'undrawn-page.pdf')
// PDFium rebuilds the missing cross-reference table.
writeFileSync(file, '%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 20000 9000] >>\nendobj\ntrailer\n<< /Root 1 0 R >>\n%%EOF\n')

const { browser, page } = await launch({ scale: 1 })
try {
  // Drawing fails in the engine while `__failDrawing` is set, as it does when it runs out of memory.
  await page.addInitScript(() => {
    window.__failDrawing = true
    const Real = window.Worker
    window.Worker = class extends Real {
      postMessage(message, transfer) {
        super.postMessage(window.__failDrawing && message?.method === 'render' ? { ...message, method: 'fails' } : message, transfer)
      }
    }
  })
  await start(page)
  await open(page, file)
  const message = page.locator('.page .page-failure')
  await message.waitFor()
  assert.match(await message.textContent(), /couldn’t draw this page/)
  // The page is wider than the window even at the smallest zoom: the message is where it can be read.
  await page.waitForTimeout(300)
  const inView = await message.evaluate((el) => {
    const range = document.createRange()
    range.selectNodeContents(el)
    const [text, view] = [range.getBoundingClientRect(), el.closest('.pdf-container').getBoundingClientRect()]
    return text.left >= view.left && text.right <= view.right && text.top >= view.top && text.bottom <= view.bottom && el.closest('.page').getBoundingClientRect().width > view.width
  })
  assert.ok(inView, 'the message is on screen')
  await page.evaluate(() => (window.__failDrawing = false))
  await page.keyboard.press('ControlOrMeta+=')
  await page.waitForSelector('.page[data-loaded="true"] canvas.page-base')
  assert.equal(await message.count(), 0, 'the message goes once the page is drawn')
  console.log('A page that can’t be drawn says so.')
} finally {
  await browser.close()
}
