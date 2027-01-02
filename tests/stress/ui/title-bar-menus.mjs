// File, View and Help in the title bar on Windows and Linux, by keyboard: Alt moves to them, Alt with
// a letter opens one, and the document gets the keyboard back. They stay out of the way of other
// keys with Alt, an open dialog and a slideshow.
import { fileURLToPath } from 'node:url'
import { launch, start, open, check, done, settled } from './harness.mjs'

const { browser, page, logs } = await launch()
const menu = () => settled(() => page.locator('.menu .menu-item .label').allTextContents().then((t) => t.join()), (t) => t !== '', 2000)
/** The menu button or the menu item that has the focus, or `document`. */
const focused = () =>
  page.evaluate(() => {
    const el = document.activeElement
    return el?.closest('.cm-content') ? 'document' : (el?.getAttribute('data-menu') ?? el?.querySelector('.label')?.textContent ?? '')
  })
const focusIs = async (name, want) => {
  const now = await settled(focused, (f) => f === want, 2000)
  check(name, now === want, now)
}

try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('txt'))
  await page.locator('.view[data-active="true"] .cm-content').click()
  await page.keyboard.press('Alt')
  await focusIs('Alt moves to File', 'file')
  await page.keyboard.press('Enter')
  await focusIs('Enter opens it on its first command', 'New tab')
  await page.keyboard.press('ArrowDown')
  await focusIs('and the arrows move in it', 'New…')
  await page.keyboard.press('Escape')
  await focusIs('Esc closes it and goes back to File', 'file')
  await page.keyboard.press('Escape')
  await focusIs('Esc again goes back to the document', 'document')
  await page.keyboard.press('Alt+h')
  check('Alt+H opens Help', /Join a shared document/.test(await menu()), await menu())
  await page.keyboard.press('Escape')
  await focusIs('and Esc goes straight back to the document', 'document')
  await page.keyboard.press('Alt')
  await page.keyboard.press('Alt+v')
  await page.locator('.menu .menu-item', { hasText: 'Full screen' }).focus()
  await page.keyboard.press('Enter')
  await focusIs('and so does picking a command', 'document')
  await page.keyboard.press('Control+Alt+f')
  check('Ctrl+Alt+F isn’t Alt+F', !(await menu()), await menu())

  await page.keyboard.press('Control+Comma')
  await page.waitForSelector('.modal-backdrop')
  await page.keyboard.press('Alt+f')
  check('nothing opens over Settings', !(await menu()), await menu())
  await page.keyboard.press('Escape')

  await open(page, fileURLToPath(new URL('../samples/L1-layout-check.pptx', import.meta.url)))
  await page.getByRole('textbox', { name: 'Slide', exact: true }).focus()
  await page.keyboard.press('Alt+F5')
  await page.waitForSelector('.presenter')
  await page.keyboard.press('Alt+f')
  check('a slideshow’s Alt+F5 and Alt+F leave the menus alone', !(await menu()) && !/file|view|help/.test(await focused()), `${await menu()} ${await focused()}`)
} finally {
  await done(browser, logs)
}
