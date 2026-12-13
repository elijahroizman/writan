// The Omarchy theme (src/lib/omarchy.ts): on Omarchy, the app's themes_read answer carries the
// palette of the Omarchy theme in use. Writan lists an Omarchy theme, uses it when no theme was
// picked, follows a switch in Omarchy, and shows nothing of it anywhere else. Writan's icon in
// Omarchy's icon sets follows the theme: Omarchy's style with the Omarchy theme, Writan's own with
// any other (`omarchy_icon`, src-tauri/src/omarchy_icons.rs).
import { readFileSync } from 'node:fs'
import { launch, start, check, done, shot } from './harness.mjs'

const palette = (name) => {
  const text = readFileSync(new URL(`../../properties/omarchy/${name}.toml`, import.meta.url), 'utf8')
  return Object.fromEntries([...text.matchAll(/^\s*([\w-]+)\s*=\s*["']([^"']*)["']/gm)].map((m) => [m[1], m[2]]))
}
const tokyo = palette('tokyo-night')
const gruvbox = palette('gruvbox')
const SHOTS = process.env.SHOTS

/** Fakes themes_read: `window.__omarchy` is the palette, or null on another system. */
const init = ({ colors, stored }) => {
  window.__omarchy = colors && { colors, light_mode_file: false, radius: 0 }
  window.__icon = []
  const real = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'themes_read') return { dir: '/home/probe/.config/writan/themes', themes: [], omarchy: window.__omarchy }
    if (cmd === 'omarchy_icon') return void window.__icon.push(args.on)
    return real(cmd, args, opts)
  }
  localStorage.setItem('workspace.themeMode', JSON.stringify('dark'))
  if (stored) localStorage.setItem('workspace.appearance', JSON.stringify({ v: 2, light: stored, dark: stored, custom: [] }))
}

const css = (page, name) => page.evaluate((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(), name)
const openAppearance = async (page) => {
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Appearance/ }).first().click()
  await page.waitForSelector('.theme-section')
}
/** What the page asked of `omarchy_icon`, in order. */
const icon = (page) => page.evaluate(() => window.__icon.join(' '))
const omarchyCard = (page) => page.locator('.theme-card', { has: page.locator('.theme-name', { hasText: /^Omarchy$/ }) })

let last = null
const run = async (setup, body) => {
  if (last) await last.browser.close()
  last = await launch({ viewport: { width: 1280, height: 900 } })
  await last.page.addInitScript(init, setup)
  try {
    await start(last.page)
    await body(last.page)
  } catch (err) {
    check('run finished', false, String(err?.stack ?? err))
  }
}

// On Omarchy, with no theme picked: Writan takes Omarchy's.
await run({ colors: tokyo }, async (page) => {
  await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--panel').trim() === '#1a1b26', null, { timeout: 5000 }).catch(() => {})
  check('Omarchy’s background is the panel', (await css(page, '--panel')) === '#1a1b26', await css(page, '--panel'))
  check('its text and accent are Writan’s', (await css(page, '--fg')) === '#a9b1d6' && (await css(page, '--accent')) === '#7aa2f7', `${await css(page, '--fg')} ${await css(page, '--accent')}`)
  const stored = await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')))
  check('it becomes the theme in use for light and dark', stored?.light === 'omarchy:live' && stored?.dark === 'omarchy:live', JSON.stringify(stored))
  check('the Omarchy theme puts Omarchy’s style of icon in, once', (await icon(page)) === 'true', await icon(page))
  check('the interface takes Omarchy’s monospace font', /monospace/.test(await page.evaluate(() => getComputedStyle(document.querySelector('.titlebar') ?? document.body).fontFamily)))
  await openAppearance(page)
  check('Settings lists the Omarchy theme', (await omarchyCard(page).count()) === 1)
  const radius = await page.evaluate(() => getComputedStyle(document.querySelector('.settings .btn, .settings button')).borderRadius)
  check('Hyprland’s square corners square the controls', radius === '0px', radius)
  if (SHOTS) await shot(page, `${SHOTS}/omarchy-tokyo-night.png`)
  await omarchyCard(page).getByRole('button', { name: 'More for Omarchy' }).click()
  const items = await page.locator('[role=menu] [role=menuitem]').allTextContents()
  check('it can’t be edited or deleted, only copied', !items.some((t) => /^(Edit|Delete)/.test(t)) && items.some((t) => /Duplicate/.test(t)), items.join(' | '))
  await page.keyboard.press('Escape')

  // Switching theme in Omarchy retints Writan.
  await page.evaluate((colors) => {
    window.__omarchy = { colors, light_mode_file: false, radius: 0 }
    window.__fake.emit('themes-changed')
  }, gruvbox)
  await page.waitForFunction(() => getComputedStyle(document.documentElement).getPropertyValue('--panel').trim() === '#282828', null, { timeout: 5000 }).catch(() => {})
  check('a switch in Omarchy changes Writan’s colors', (await css(page, '--panel')) === '#282828', await css(page, '--panel'))
  if (SHOTS) await shot(page, `${SHOTS}/omarchy-gruvbox.png`)

  // Mid-switch the palette is missing for a moment; the last one stays.
  await page.evaluate(() => {
    window.__omarchy = null
    window.__fake.emit('themes-changed')
  })
  await page.waitForTimeout(400)
  check('a palette missing mid-switch keeps the last one', (await css(page, '--panel')) === '#282828' && (await omarchyCard(page).count()) === 1, await css(page, '--panel'))
  check('a switch in Omarchy, or a palette missing mid-switch, leaves the icon alone', (await icon(page)) === 'true', await icon(page))

  // Another of Writan's themes brings Writan's own icon back, and the Omarchy theme Omarchy's.
  await page.locator('.theme-card .theme-name', { hasText: /^Clay$/ }).click()
  await page.waitForFunction(() => window.__icon.length === 2, null, { timeout: 5000 }).catch(() => {})
  check('another theme brings Writan’s own icon back', (await icon(page)) === 'true false', await icon(page))
  await omarchyCard(page).locator('.theme-name').click()
  await page.waitForFunction(() => window.__icon.length === 3, null, { timeout: 5000 }).catch(() => {})
  check('the Omarchy theme puts Omarchy’s style back', (await icon(page)) === 'true false true', await icon(page))
})

// On Omarchy, with a theme picked before: it stays, and Omarchy's is offered.
await run({ colors: tokyo, stored: 'clay' }, async (page) => {
  await openAppearance(page)
  await omarchyCard(page).waitFor({ timeout: 5000 }).catch(() => {})
  check('a picked theme stays picked', (await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).dark)) === 'clay' && (await css(page, '--accent')) !== '#7aa2f7', await css(page, '--accent'))
  check('the Omarchy theme is still offered', (await omarchyCard(page).count()) === 1)
  check('the font is Writan’s own', !/monospace/.test(await page.evaluate(() => getComputedStyle(document.querySelector('.titlebar') ?? document.body).fontFamily)))
  check('and so is the icon', (await icon(page)) === 'false', await icon(page))
})

// Anywhere else: no Omarchy theme.
await run({ colors: null }, async (page) => {
  await openAppearance(page)
  await page.waitForTimeout(400)
  check('off Omarchy the theme isn’t listed', (await omarchyCard(page).count()) === 0)
  if (SHOTS) await shot(page, `${SHOTS}/omarchy-off.png`)
  check('off Omarchy the icon is never touched', (await icon(page)) === '', await icon(page))
  check('and Writan keeps its own theme', (await page.evaluate(() => localStorage.getItem('workspace.appearance'))) === null && (await css(page, '--panel')) === '#111112', await css(page, '--panel'))
})

await done(last.browser, last.logs)
