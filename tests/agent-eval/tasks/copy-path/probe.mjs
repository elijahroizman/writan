// Hidden probe for the copy-path task. The grader copies it (with harness.mjs) into the run's repo
// under tests/zz-eval/ after the agent finishes, against a VITE_TEST_HOOKS build served at
// WRITAN_URL. Prints one JSON line: { checks: { name: boolean }, notes: [...] }.
import { join } from 'node:path'
import { readFileSync } from 'node:fs'
import { launch, start, open } from './harness.mjs'

const repo = process.argv[2]
const docPath = join(repo, 'scripts/tour/Library Update.docx')
const checks = {}
const notes = []
const note = (s) => notes.push(String(s).slice(0, 300))

// Record clipboard writes from the web API and from any Tauri clipboard plugin.
function recordClipboard() {
  window.__copied = []
  const wrap = () => {
    if (!navigator.clipboard) return
    const orig = navigator.clipboard.writeText?.bind(navigator.clipboard)
    navigator.clipboard.writeText = async (t) => {
      window.__copied.push(String(t))
      try { await orig?.(t) } catch {}
    }
  }
  wrap()
  const t = window.__TAURI_INTERNALS__
  if (t) {
    const inv = t.invoke
    t.invoke = async (cmd, args, opts) => {
      if (/clipboard/i.test(cmd)) window.__copied.push(String(args?.text ?? args?.data ?? JSON.stringify(args)))
      return inv(cmd, args, opts)
    }
  }
}

const shortcuts = readFileSync(join(repo, 'src/state/shortcuts.ts'), 'utf8')
const idMatch = shortcuts.match(/\{\s*id:\s*'([^']+)'[^}]*keys:\s*(?:isMac \? )?'(?:\\u2325\\u21e7\\u2318|⌥⇧⌘)C'/i)
const id = idMatch?.[1]
checks.registry_default_keys = !!id
note(`id=${id}`)

const menu = readFileSync(join(repo, 'src-tauri/src/menu.rs'), 'utf8')
const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
// Anchored on the id, so a neighbouring `Item("x", label, None)` can't run on into this one.
const menuItem = (id && new RegExp(`\\bItem\\(\\s*"${esc(id)}"\\s*,\\s*(?:"(?:[^"\\\\]|\\\\.)*"|[\\w.]+)\\s*,\\s*Some\\(\\s*"([^"]+)"\\s*\\)`).exec(menu))
  ?? (id && new RegExp(`\\bitem\\(\\s*[\\w.&]+\\s*,\\s*[\\w.&]+\\s*,\\s*"${esc(id)}"\\s*,\\s*(?:"(?:[^"\\\\]|\\\\.)*"|[\\w.]+)\\s*,\\s*Some\\(\\s*"([^"]+)"\\s*\\)`).exec(menu))
checks.native_menu_item = !!menuItem && ['CmdOrCtrl', 'Alt', 'Shift'].every((k) => menuItem[1].split('+').includes(k)) && menuItem[1].split('+').length === 4 && /\+C$/i.test(menuItem[1])
note(`menu=${menuItem?.[1]}`)

const { browser, page, logs } = await launch({ init: recordClipboard, viewport: { width: 1400, height: 900 } })
const copied = () => page.evaluate(() => window.__copied.slice())
const reset = () => page.evaluate(() => { window.__copied.length = 0 })
const palette = async (q) => {
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+k')
  await page.locator('.palette-input').waitFor({ timeout: 5000 })
  await page.locator('.palette-input').fill(q)
  await page.waitForTimeout(300)
}
const findItem = () => page.locator('.palette-item').filter({ hasText: /copy (the )?(file )?path/i }).first()

try {
  await start(page)
  await open(page, docPath)
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path), null, { timeout: 30000 })
  await page.waitForTimeout(1500)
  const activePath = await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.tabs.find((t) => t.id === ws.activeId)?.path
  })
  note(`activePath=${activePath}`)

  // 1. The palette offers it for a saved document, with this platform's keys.
  await palette('copy file path')
  const item = findItem()
  checks.palette_offers = (await item.count()) > 0 && !(await item.getAttribute('aria-disabled'))
  const kbd = checks.palette_offers ? (await item.locator('kbd').first().textContent().catch(() => '')) ?? '' : ''
  note(`kbd=${kbd}`)
  checks.palette_keys_linux = /ctrl/i.test(kbd) && /alt/i.test(kbd) && /shift/i.test(kbd) && /\bC\b/.test(kbd) && !/[⌘⌥⇧⌃]/.test(kbd)

  // 2. Running it copies the exact path.
  await reset()
  if (checks.palette_offers) {
    await item.click()
    await page.waitForTimeout(800)
  }
  const fromPalette = await copied()
  note(`palette copied=${JSON.stringify(fromPalette)}`)
  checks.palette_copies_path = fromPalette.includes(activePath)

  // 3. The shortcut copies it too.
  await page.keyboard.press('Escape')
  await page.locator('.tab.active').first().click().catch(() => {})
  await reset()
  await page.keyboard.press('Control+Alt+Shift+C')
  await page.waitForTimeout(800)
  const fromKeys = await copied()
  note(`keys copied=${JSON.stringify(fromKeys)}`)
  checks.shortcut_copies_path = fromKeys.includes(activePath)

  // 4. The in-app File menu (Linux) lists it.
  await page.keyboard.press('Escape')
  const fileBtn = page.locator('.linux-menubar button', { hasText: /^File$/ }).first()
  if (await fileBtn.count()) {
    await fileBtn.click()
    await page.waitForTimeout(300)
    checks.linux_file_menu = (await page.locator('.menu .menu-item').filter({ hasText: /copy (file )?path/i }).count()) > 0
    await page.keyboard.press('Escape')
  } else {
    checks.linux_file_menu = false
    note('no linux menubar')
  }

  // 5. Not offered (or disabled) for a document that isn't saved on disk, and does nothing there.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForTimeout(1500)
  await palette('copy file path')
  const unsaved = findItem()
  const offered = (await unsaved.count()) > 0 && !(await unsaved.getAttribute('aria-disabled'))
  await page.keyboard.press('Escape')
  await reset()
  await page.keyboard.press('Control+Alt+Shift+C')
  await page.waitForTimeout(600)
  const stray = (await copied()).filter((t) => t)
  note(`unsaved offered=${offered} copied=${JSON.stringify(stray)}`)
  checks.unsaved_not_offered = !offered && !stray.some((t) => /[\\/]/.test(t))
} catch (e) {
  note(`error: ${e.message}`)
} finally {
  const errors = logs.filter((l) => l.startsWith('[pageerror]'))
  checks.no_page_errors = errors.length === 0
  if (errors.length) note(errors.slice(0, 3).join(' | '))
  await browser.close()
  console.log(JSON.stringify({ checks, notes }))
}
