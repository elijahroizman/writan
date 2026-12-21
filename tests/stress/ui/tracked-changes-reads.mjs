// The Tracked changes list stays live while typing and moving the caret, and reads the full list
// from the engine only when a tracked change changed.
// node tests/stress/ui/tracked-changes-reads.mjs
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const { browser, page, logs } = await launch()
await page.addInitScript(() => localStorage.setItem('workspace.authorName', 'Ada'))
await start(page)

const section = page.locator('.section:visible', { has: page.getByRole('switch', { name: 'Track changes' }) })
const items = () => page.locator('.revision:visible').allTextContents()
// Counts the engine's full reads of the list from here on (`reads()` gives how many so far).
const count = () =>
  page.evaluate(() => {
    const e = window.__docxEditor
    const read = e.doc.revisions.bind(e.doc)
    window.__reads = 0
    window.__fresh = () => JSON.parse(read())
    e.doc.revisions = () => {
      window.__reads++
      return read()
    }
  })
const reads = () => page.evaluate(() => window.__reads)
const live = async () => {
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
  return page.evaluate(() => {
    const e = window.__docxEditor
    const fresh = window.__fresh()
    const shown = [...document.querySelectorAll('.revision')].filter((li) => li.checkVisibility()).length
    return JSON.stringify(e.revisions()) === JSON.stringify(fresh) && shown === Math.min(fresh.length, 50) ? fresh.length : -1
  })
}
const keys = async (list) => {
  for (const k of list) await page.keyboard.press(k)
}
const moves = ['ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowDown', 'ArrowLeft', 'End', 'Home', 'ArrowDown', 'ArrowUp', 'ArrowRight']
const toggleTracking = async () => {
  await section.getByRole('switch', { name: 'Track changes' }).click()
  await page.locator('.wp-input:visible').focus()
}

// ── A document without tracked changes
await open(page, resolve(samples, 'L1-layout-check.docx'))
await page.locator('.docx-page').first().waitFor()
await section.waitFor()
await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
await count()
await page.locator('.wp-input:visible').focus()
await keys(moves)
await page.keyboard.type('Plain typing in a normal document. ', { delay: 10 })
await keys(['Enter', 'Backspace', ...moves])
check('a normal document lists no tracked changes', (await live()) === 0 && (await items()).length === 0, JSON.stringify(await items()))
check('typing and caret moves read the list from the engine no times', (await reads()) === 0, String(await reads()))
await toggleTracking()
await page.keyboard.type('new', { delay: 10 })
check('tracked typing shows up in the list straight away', (await live()) === 1 && (await items())[0] === 'InsertedAdanew', JSON.stringify(await items()))
check('and was read from the engine for it', (await reads()) > 0, String(await reads()))
await toggleTracking()

// ── A document with tracked changes
await open(page, resolve(samples, 'tracked-changes.docx'))
await page.locator('.revision-list:visible').waitFor()
await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)
await page.waitForFunction(() => [...document.querySelectorAll('.revision')].filter((li) => li.checkVisibility()).length === 3)
const listed = await items()
check('the document lists its three changes', listed.length === 3, JSON.stringify(listed))
await count()
await page.locator('.docx-page-content:visible span').first().click()
await keys(moves)
await keys(['Control+Home', ...moves, 'Control+End'])
check('caret moves keep the list', (await live()) === 3 && JSON.stringify(await items()) === JSON.stringify(listed), JSON.stringify(await items()))
check('caret moves read the list from the engine no times', (await reads()) === 0, String(await reads()))

// Typing in a new paragraph after the changes, with tracking off.
await keys(['Control+End', 'Enter'])
await page.keyboard.type('Untracked words beside the changes.', { delay: 10 })
await keys(['Backspace', 'Backspace', ...moves])
check('untracked typing keeps the list', (await live()) === 3 && JSON.stringify(await items()) === JSON.stringify(listed), JSON.stringify(await items()))
check('untracked typing reads the list from the engine no times', (await reads()) === 0, String(await reads()))

// Tracked typing, accepting and undoing each change the list at once.
await toggleTracking()
await page.keyboard.type(' more', { delay: 10 })
const tracked = await live()
const withMore = await items()
check('tracked typing adds a change to the list', tracked > 3 && withMore.includes('InsertedAda more'), JSON.stringify(withMore))
await toggleTracking()
await page.getByRole('button', { name: 'Accept all' }).click()
check('accepting all empties the list', (await live()) === 0 && (await items()).length === 0, JSON.stringify(await items()))
await page.locator('.wp-input:visible').focus()
await page.keyboard.press(process.platform === 'darwin' ? 'Meta+z' : 'Control+z')
check('undo brings every change back', (await live()) === tracked && JSON.stringify(await items()) === JSON.stringify(withMore), JSON.stringify(await items()))

await done(browser, logs)
