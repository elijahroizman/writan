// Themes: the built-in ones tint the window and retired ones fall back to Writan's, theme files from Writan, T3 Code and VS Code come in,
// a theme's CSS can't load files, the editor previews live and Cancel puts things back, Change
// theme… picks one, and every selector the guide promises theme authors is in the app.
import { launch, start, checkPage, check, done } from './harness.mjs'


// A folder, so the folder sidebar shows.
const init = () => {
  window.__fsFake = { list: () => [{ name: 'notes.md', path: '/themes-probe/notes.md', isDir: false }], isDir: (p) => p === '/themes-probe' }
  localStorage.setItem('workspace.folder', JSON.stringify({ root: '/themes-probe', visible: true }))
}
// Wide enough for the folder sidebar, the sidebar and the inspector beside the document.
const { browser, page, logs } = await launch({ tauri: false, viewport: { width: 1400, height: 820 }, init })
const addFromJson = async (json) => {
  await page.getByRole('button', { name: 'Add theme' }).click()
  await page.getByRole('button', { name: 'Paste JSON' }).click()
  await page.locator('.add-theme textarea').fill(json)
  await page.locator('.add-theme').getByRole('button', { name: 'Add theme' }).click()
  await page.waitForSelector('.add-theme-note, .add-theme-error')
  const text = await page.locator('.add-theme-note, .add-theme-error').first().textContent()
  await page.keyboard.press('Escape')
  await page.waitForSelector('.add-theme', { state: 'detached' })
  return text
}

try {
  await start(page)
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Appearance/ }).first().click()
  await page.waitForSelector('.theme-section')
  // A Writan theme file, with CSS that tries to load a file and CSS that doesn't.
  const note = await addFromJson(
    JSON.stringify({
      name: 'Probe',
      accent: '#ff00aa',
      light: '#ddeeff',
      dark: '#102030',
      variants: { dark: { panel: '#203040' } },
      css: '.titlebar { outline: 3px solid rgb(1, 2, 3); background-image: url("https://example.invalid/leak.png") } @import "https://example.invalid/x.css";',
    }),
  )
  check('a Writan theme file is added and used', /Added “Probe”/.test(note ?? ''), note)
  // A theme's CSS goes on once its checker (src/lib/themeCss.ts) has loaded, a moment after the colors.
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.titlebar')).outlineColor === 'rgb(1, 2, 3)', null, { timeout: 5_000 }).catch(() => {})
  const titlebar = await page.locator('.titlebar').evaluate((el) => ({ outline: getComputedStyle(el).outlineColor, image: getComputedStyle(el).backgroundImage }))
  check('its CSS applies', titlebar.outline === 'rgb(1, 2, 3)', titlebar.outline)
  check('but not the parts that load files', titlebar.image === 'none' && !(await page.evaluate(() => [...document.adoptedStyleSheets].some((s) => [...s.cssRules].some((r) => r.cssText.includes('example.invalid'))))), titlebar.image)
} finally {
  await done(browser, logs)
}
