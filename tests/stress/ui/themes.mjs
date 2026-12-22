// Themes: the built-in ones tint the window and retired ones fall back to Writan's, theme files from Writan, T3 Code and VS Code come in,
// a theme's CSS can't load files, the editor previews live and Cancel puts things back, Change
// theme… picks one, and every selector the guide promises theme authors is in the app.
import { readFileSync } from 'node:fs'
import { launch, start, checkPage, check, done } from './harness.mjs'

const source = readFileSync(new URL('../../../src/lib/themes.ts', import.meta.url), 'utf8')
const hooks = [...source.slice(source.indexOf('THEME_CSS_HOOKS')).matchAll(/selector: '([^']+)'/g)].map((m) => m[1])

// A folder, so the folder sidebar shows.
const init = () => {
  window.__fsFake = { list: () => [{ name: 'notes.md', path: '/themes-probe/notes.md', isDir: false }], isDir: (p) => p === '/themes-probe' }
  localStorage.setItem('workspace.folder', JSON.stringify({ root: '/themes-probe', visible: true }))
}
// Wide enough for the folder sidebar, the sidebar and the inspector beside the document.
const { browser, page, logs } = await launch({ tauri: false, viewport: { width: 1400, height: 820 }, init })
// Built-in colors are applied before the app renders. Check that first render without
// navigating a second time with start(), which would read the settings all over again.
const reloadTheme = async () => {
  await page.reload()
  await page.waitForFunction(() => !!window.__workspace && !!document.querySelector('.app'), null, { timeout: 15000 })
  await checkPage(page)
}
const vars = (...names) => page.evaluate((names) => names.map((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim()), names)
/** HSL saturation of a computed rgb() color. */
const saturation = (color) => {
  const [r, g, b] = color.match(/[\d.]+/g).slice(0, 3).map((v) => Number(v) / 255)
  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const l = (max + min) / 2
  return max === min ? 0 : (max - min) / (l > 0.5 ? 2 - max - min : max + min)
}
const surface = (name) =>
  page.evaluate((name) => {
    const i = document.createElement('i')
    i.style.color = `var(${name})`
    document.body.append(i)
    const c = getComputedStyle(i).color
    i.remove()
    return c
  }, name)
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
  const seen = new Set()
  const look = async () => {
    for (const h of hooks) if (await page.locator(h).count()) seen.add(h)
  }

  // Built-in themes carry their hue on the surfaces, in both appearances.
  const hue = (color) => {
    const [r, g, b] = color.match(/[\d.]+/g).slice(0, 3).map((v) => Number(v) / 255)
    const max = Math.max(r, g, b)
    const d = max - Math.min(r, g, b)
    return (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) * 60
  }
  const HUES = { clay: 15, saffron: 38, fern: 154, tide: 199, lilac: 258 }
  for (const mode of ['light', 'dark']) {
    await page.evaluate((mode) => window.__workspace.useWorkspace.getState().setThemeMode(mode), mode)
    for (const [id, want] of Object.entries(HUES)) {
      await page.evaluate((id) => {
        localStorage.setItem('workspace.appearance', JSON.stringify({ v: 2, light: id, dark: id, custom: [] }))
      }, id)
      await reloadTheme()
      const [panel, chrome] = [await surface('--panel'), await surface('--chrome')]
      const off = Math.abs(((hue(panel) - want + 540) % 360) - 180)
      check(`${id} tints the ${mode} sidebars and title bar`, saturation(panel) > 0.12 && saturation(chrome) > 0.12 && off < 25, `${panel} ${chrome}`)
    }
  }
  // Someone using a built-in that's gone moves to Writan's own.
  await page.evaluate(() => localStorage.setItem('workspace.appearance', JSON.stringify({ light: 'ocean', dark: 'iris', custom: [] })))
  await reloadTheme()
  check('a retired built-in theme moves to Writan’s own', saturation(await surface('--panel')) < 0.05, await surface('--panel'))
  await page.evaluate(() => localStorage.setItem('workspace.appearance', JSON.stringify({ light: 'workspace', dark: 'workspace', custom: [] })))
  await page.evaluate(() => window.__workspace.useWorkspace.getState().setThemeMode('dark'))
  await reloadTheme()
  await look()

  // A document shows the workbench's selectors.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForSelector('.workbench .canvas')
  await look()

  // Change theme… lists the themes and uses the one picked.
  await page.keyboard.press('Control+Alt+A')
  await page.waitForSelector('.palette')
  await look()
  check('Change theme… lists the themes', (await page.locator('.palette-item').allTextContents()).some((t) => t.includes('Fern')))
  await page.locator('.palette-input').fill('fern')
  await page.keyboard.press('Enter')
  await page.waitForTimeout(200)
  check('picking a theme uses it for light and dark', (await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')))).dark === 'fern')

  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Appearance/ }).first().click()
  await page.waitForSelector('.theme-section')
  const iconLabels = await page.locator('.choice-tiles[aria-label="App icon"] .choice-tile-content > span').allTextContents()
  check('the middle app icon choice is named for the theme accent', iconLabels[1] === 'Accent', iconLabels.join(', '))
  await look()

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
  const [accent, panel] = await vars('--accent', '--panel')
  check('its accent and its own panel color apply', accent === '#ff00aa' && panel === '#203040', `${accent} ${panel}`)
  // A theme's CSS goes on once its checker (src/lib/themeCss.ts) has loaded, a moment after the colors.
  await page.waitForFunction(() => getComputedStyle(document.querySelector('.titlebar')).outlineColor === 'rgb(1, 2, 3)', null, { timeout: 5_000 }).catch(() => {})
  const titlebar = await page.locator('.titlebar').evaluate((el) => ({ outline: getComputedStyle(el).outlineColor, image: getComputedStyle(el).backgroundImage }))
  check('its CSS applies', titlebar.outline === 'rgb(1, 2, 3)', titlebar.outline)
  check('but not the parts that load files', titlebar.image === 'none' && !(await page.evaluate(() => [...document.adoptedStyleSheets].some((s) => [...s.cssRules].some((r) => r.cssText.includes('example.invalid'))))), titlebar.image)

  // VS Code's own format, comments and all, and T3 Code's.
  const vscode = await addFromJson(`{
    // A VS Code theme
    "name": "Code Probe",
    "type": "dark",
    "colors": { "editor.background": "#112233", "button.background": "#33aa55", "sideBar.background": "#0a1a2a", },
  }`)
  check('a VS Code theme is added', /Added “Code Probe”/.test(vscode ?? ''), vscode)
  // The editor's background is the panel documents and sidebars share; the sidebar's own color isn't used.
  check('its colors become Writan’s', (await vars('--canvas', '--accent', '--panel')).join() === '#112233,#33aa55,#112233', (await vars('--canvas', '--accent', '--panel')).join())
  const t3 = await addFromJson(JSON.stringify({ name: 'T3 Probe', appearance: 'dark', canvas: '#1a1b26', accent: '#7aa2f7', colors: { text: '#c0caf5' } }))
  check('a T3 Code theme is added', /Added “T3 Probe”/.test(t3 ?? ''), t3)
  check('its text color comes along', (await vars('--fg'))[0] === '#c0caf5', (await vars('--fg'))[0])
  const bad = await addFromJson('{"name": "Nothing"}')
  check('a file that isn’t a theme says so', /isn’t a Writan, T3 Code or VS Code theme/.test(bad ?? ''), bad)

  // The editor previews live, and Cancel puts the theme back.
  const before = (await vars('--accent'))[0]
  await page.getByRole('button', { name: 'Create theme' }).click()
  await page.waitForSelector('.theme-panel')
  await look()
  await page.locator('.theme-panel input[type=color]').first().evaluate((el) => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, '#00ffaa')
    el.dispatchEvent(new Event('input', { bubbles: true }))
  })
  await page.waitForTimeout(100)
  check('the editor shows a change at once', (await vars('--accent'))[0] === '#00ffaa', (await vars('--accent'))[0])
  const typed = page.getByLabel('Accent value', { exact: true })
  await typed.click()
  await page.keyboard.press('ControlOrMeta+a')
  await page.keyboard.type('#e07a1f', { delay: 20 })
  check('a color can be typed, though its first half is a color too', (await typed.inputValue()) === '#e07a1f' && (await vars('--accent'))[0] === '#e07a1f', `${await typed.inputValue()} ${(await vars('--accent'))[0]}`)
  check('Esc in the editor leaves Settings open', await page.locator('.theme-panel .field input').first().press('Escape').then(() => page.locator('.settings').count()) === 1)
  check('closing it puts the theme back', (await vars('--accent'))[0] === before, (await vars('--accent'))[0])

  // Saving keeps it; its menu has the actions.
  await page.getByRole('button', { name: 'Create theme' }).click()
  await page.locator('.theme-panel .field input').first().fill('Saved Probe')
  await page.getByRole('button', { name: 'Save theme' }).click()
  const stored = await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')))
  check('a saved theme is kept and used', stored.custom.some((t) => t.name === 'Saved Probe' && stored.dark === t.id))
  await page.getByRole('button', { name: 'More for Saved Probe' }).click()
  await look()
  const items = await page.locator('.menu .menu-item').allTextContents()
  check('a theme’s menu edits, duplicates, exports and deletes', ['Edit…', 'Duplicate and edit…', 'Export…', 'Delete'].every((l) => items.includes(l)), items.join(', '))
  await page.keyboard.press('Escape')
  check('Esc closes a theme’s menu and leaves Settings open', (await page.locator('.menu').count()) === 0 && (await page.locator('.settings').count()) === 1)
  await page.getByRole('button', { name: 'More for Saved Probe' }).click()
  await page.locator('.menu').getByText('Delete', { exact: true }).click()
  await page.waitForTimeout(200)
  await look()
  await page.keyboard.press('Escape')

  const missing = hooks.filter((h) => !seen.has(h))
  check('every selector the theme guide names is in the app', missing.length === 0, missing.join(', '))
} finally {
  await done(browser, logs)
}
