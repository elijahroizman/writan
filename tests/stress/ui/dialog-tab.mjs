// Tab and Shift+Tab stay in the open dialog, and closing it puts the focus back on what opened it
// (src/lib/modalFocus.ts, for every Modal).
// node tests/stress/ui/dialog-tab.mjs   (ENGINE=webkit for WebKit)
import { join, resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const S = resolve(import.meta.dirname, '../samples')
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const { browser, page, logs } = await launch()

/** The names of what Tab (or Shift+Tab) stops at in `times` presses, with “outside” for anything not in `within`. */
async function round(within, key, times) {
  const seen = []
  for (let i = 0; i < times; i++) {
    await page.keyboard.press(key)
    seen.push(await page.evaluate((within) => {
      const el = document.activeElement
      return el?.closest(within) ? (el.getAttribute('aria-label') ?? el.labels?.[0]?.textContent ?? el.textContent).trim() || el.tagName : `outside: ${el?.className || el?.tagName}`
    }, within))
  }
  return seen
}
const focused = (selector) => page.waitForFunction((s) => document.activeElement?.matches(s), selector, { timeout: 3000 }).then(() => true, () => false)
const gone = (selector) => page.waitForSelector(selector, { state: 'detached' })
const stays = (seen) => seen.every((s) => !s.startsWith('outside'))

try {
  await start(page)

  // ── Join a shared document
  const joinButton = 'button[aria-label="Join a shared document…"]'
  await page.locator(joinButton).focus()
  await page.keyboard.press('Enter')
  await page.locator('.share-join input').waitFor()
  await page.locator('.share-join input').fill('123 456')
  const forward = await round('.share-join', 'Tab', 4)
  check('Tab goes around the Join dialog', forward.join() === 'Cancel,Join,Code,Cancel', forward.join())
  const back = await round('.share-join', 'Shift+Tab', 4)
  check('and Shift+Tab goes around it the other way', back.join() === 'Code,Join,Cancel,Code', back.join())

  // Another dialog over it.
  await page.keyboard.press('Enter')
  await page.locator('#name-title').waitFor()
  const over = [...(await round('[aria-labelledby="name-title"]', 'Tab', 3)), ...(await round('[aria-labelledby="name-title"]', 'Shift+Tab', 3))]
  check('with another dialog over it, only that one has the focus', stays(over), over.join())
  await page.keyboard.press('Escape')
  await gone('#name-title')
  check('closing that one gives the focus back to the field', await focused('.share-join input'))
  await page.keyboard.press('Escape')
  await gone('.share-join')
  check('closing Join gives the focus back to its button', await focused(joinButton))

  // ── The command palette
  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  const palette = [...(await round('.palette', 'Shift+Tab', 3)), ...(await round('.palette', 'Tab', 4))]
  check('Tab and Shift+Tab stay in the command palette', stays(palette), palette.join())
  await page.locator('.modal-backdrop').click({ position: { x: 60, y: 600 } })
  await gone('.palette')
  check('a click beside the palette closes it, and gives the focus back too', await focused(joinButton))

  // ── Settings, opened from a document, with a menu, a dialog and a panel over it
  await open(page, join(S, 'S3-text-mixed-eol.txt'))
  const text = '.view[data-active=true] .cm-content'
  await page.locator(text).click()
  await page.keyboard.press(`${mod}+,`)
  await page.locator('.settings').waitFor()
  const settings = [...(await round('.settings', 'Shift+Tab', 3)), ...(await round('.settings', 'Tab', 6))]
  check('Tab and Shift+Tab stay in Settings', stays(settings), settings.join())
  await page.locator('.settings-nav-item', { hasText: 'Appearance' }).click()
  const more = page.locator('.settings button[aria-label^="More for "]').first()
  await more.focus()
  await page.keyboard.press('Enter')
  await page.locator('.menu').waitFor()
  await page.keyboard.press('ArrowDown')
  check('a menu of Settings has the focus', await focused('.menu-item'))
  await page.keyboard.press('Tab')
  await gone('.menu')
  check('Tab closes it, back on its button', await more.evaluate((el) => el === document.activeElement))
  await page.locator('button[title="Starts as a copy of the theme you’re using"]').click()
  await page.locator('[data-theme-editor] input').first().waitFor()
  const stops = await round('.settings, [data-theme-editor]', 'Tab', 120)
  const inPanel = await page.evaluate(() => !!document.querySelector('[data-theme-editor] input'))
  check('Tab goes around Settings and the theme editor over it', inPanel && stays(stops) && stops.includes('Name') && stops.includes('Search settings'), stops.filter((s) => s.startsWith('outside')).join())
  await page.locator('[data-theme-editor] input').first().focus()
  await page.keyboard.press('Escape')
  await gone('[data-theme-editor]')
  await page.keyboard.press('Escape')
  await gone('.settings')
  check('closing Settings gives the focus back to the document', await focused(text))

  // ── From a field beside the document, not only from the document
  await page.keyboard.press(`${mod}+f`)
  const find = '.view[data-active=true] input'
  await page.locator(find).first().waitFor()
  await page.locator(find).first().focus()
  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.press('Escape')
  await gone('.palette')
  check('closing the palette gives the focus back to the find field it was opened from', await focused(find))

  // ── A dialog with no field to start in
  await page.locator(text).click()
  await page.keyboard.press(`${mod}+Home`)
  await page.keyboard.press('ArrowRight')
  await page.keyboard.press(`${mod}+k`)
  await page.locator('.palette-input').waitFor()
  await page.keyboard.type('Bundle open')
  await page.keyboard.press('Enter')
  await page.locator('.bundle-dialog').waitFor()
  check('a dialog with nothing to type in takes the focus itself', await focused('.bundle-dialog'))
  const before = await page.locator(text).textContent()
  await page.keyboard.type('stray')
  check('so typing doesn’t reach the document behind it', (await page.locator(text).textContent()) === before)
  await page.keyboard.press('Escape')
  await gone('.bundle-dialog')
  check('which gets the focus back', await focused(text))
  await page.keyboard.press(`${mod}+,`)
  await page.locator('.settings').waitFor()
  await page.keyboard.type('stray')
  check('nor does typing in Settings, opened straight from the document', (await page.locator(text).textContent()) === before)
  await page.keyboard.press('Escape')
  await gone('.settings')
  await page.keyboard.type('Z')
  check('and the cursor is where it was', (await page.locator(text).textContent()) === `${before[0]}Z${before.slice(1)}`, await page.locator(text).textContent())

  // ── Sort, in a sheet, which keeps its other keys from the grid. A tab in the background may have one open.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.getByRole('textbox', { name: 'Cells', exact: true }).waitFor()
  await page.evaluate(() => window.__sheets.run({ sheet: 0, cmd: 'paste', range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Region\tSales\nNorth\t1\nSouth\t2' }))
  await page.locator('.view[data-active="true"]').getByRole('button', { name: 'Sort by…', exact: true }).click()
  await page.locator('.sort-dialog').waitFor()
  const sort = [...(await round('.sort-dialog', 'Tab', 8)), ...(await round('.sort-dialog', 'Shift+Tab', 8))]
  check('Tab and Shift+Tab stay in the Sort dialog', stays(sort), sort.join())
  await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    s.activate(s.tabs.find((t) => t.kind === 'txt').id)
  })
  await page.locator(text).click()
  await page.keyboard.press(`${mod}+n`)
  await page.locator('.new-file').waitFor()
  const other = await round('.new-file', 'Tab', 12)
  check('a dialog left open in another tab leaves Tab to the one in front', stays(other), other.join())
} finally {
  await done(browser, logs)
}
