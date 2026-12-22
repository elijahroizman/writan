// The grid draws only the cells that show, even when it first measures itself before its styles
// apply. WebKit does that while another editor's styles are loading, and the grid's scroller is then
// as tall as the whole sheet: drawing all of a large one froze the app.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { TMP, check, done, launch, open, start } from './harness.mjs'

const ROWS = 5000
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'viewport.csv')
writeFileSync(file, Array.from({ length: ROWS }, (_, r) => Array.from({ length: 10 }, (_, c) => `r${r + 1}c${c + 1}`).join(',')).join('\n'))

const { browser, page, logs } = await launch()
await start(page)
await page.evaluate(() => {
  const style = document.createElement('style')
  style.id = 'unstyled'
  style.textContent = '.sg-scroller { position: static !important; overflow: visible !important; }'
  document.head.append(style)
  window.__drawn = 0
  window.__tallest = 0
  new MutationObserver(() => {
    window.__drawn = Math.max(window.__drawn, document.querySelector('.sg-cells')?.childElementCount ?? 0)
    window.__tallest = Math.max(window.__tallest, document.querySelector('.sg-scroller')?.clientHeight ?? 0)
  }).observe(document.body, { childList: true, subtree: true })
})
await open(page, file)
await page.waitForSelector('.sg-cells > *', { timeout: 60000 })
check('the scroller started out as tall as the sheet', (await page.evaluate(() => window.__tallest)) > ROWS * 10)

await page.evaluate(() => document.getElementById('unstyled').remove())
await page.waitForFunction(() => document.querySelector('.sg-scroller').clientHeight < window.innerHeight)
await page.evaluate(() => { document.querySelector('.sg-scroller').scrollTop = 40000 })
await page.waitForFunction(() => /r2\d\d\dc1/.test(document.querySelector('.sg-cells').textContent))
const drawn = await page.evaluate(() => window.__drawn)
check('it never drew more than the window could show', drawn > 0 && drawn < 2000, `${drawn} elements`)

await done(browser, logs)
