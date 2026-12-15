// The layout follows the window's size on every system: in a narrow window a side panel gives way
// to the document (src/state/tileFit.ts), and on Linux and Windows File, View and Help fold into one
// button. Omarchy, where Hyprland tiles the window, also loses the window buttons and the drag area.
// The macOS and Windows runs pick their chrome by navigator.platform.
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const docx = resolve(import.meta.dirname, '../samples/L1-layout-check.docx')
const look = (page) =>
  page.evaluate(() => {
    const shown = (sel) => [...document.querySelectorAll(sel)].some((el) => el.getBoundingClientRect().width > 0)
    const canvas = [...document.querySelectorAll('.canvas')].find((el) => el.getBoundingClientRect().width > 0)
    return {
      left: shown('.pane.left'),
      right: shown('.pane.right'),
      canvas: Math.round(canvas?.getBoundingClientRect().width ?? 0),
      controls: shown('.window-controls'),
      drag: document.querySelectorAll('.titlebar[data-tauri-drag-region], .titlebar [data-tauri-drag-region]').length,
      fileMenu: [...document.querySelectorAll('.app-menu-button')].some((b) => b.textContent === 'File'),
      menuButton: !!document.querySelector('.app-menu-button[aria-label="Menu"]'),
      mac: !!document.querySelector('.titlebar.mac'),
    }
  })
const openDoc = async (page) => {
  await open(page, docx)
  await page.locator('.canvas').first().waitFor()
  await page.waitForTimeout(1500)
}
const resize = async (page, width, height) => {
  await page.setViewportSize({ width, height })
  await page.waitForTimeout(300)
}

/** Panels give way in a narrow window, come back in a wide one, and swap when asked. */
const panels = async (page, name) => {
  await resize(page, 950, 1050)
  let now = await look(page)
  check(`${name}: a 950-wide window keeps one panel, the inspector`, now.right && !now.left, JSON.stringify(now))
  check(`${name}: the document keeps at least 560 pixels`, now.canvas >= 560, JSON.stringify(now))
  await page.getByRole('button', { name: /Show sidebar/ }).click()
  await page.waitForTimeout(200)
  now = await look(page)
  check(`${name}: asking for the sidebar shows it in place of the inspector`, now.left && !now.right, JSON.stringify(now))
  await resize(page, 1600, 1000)
  now = await look(page)
  check(`${name}: a wide window shows both panels`, now.left && now.right, JSON.stringify(now))
  return now
}

// Omarchy: Hyprland's tiles.
{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 1050 }, init: () => (window.__writanOmarchy = true) })
  try {
    await start(page)
    await openDoc(page)
    const now = await look(page)
    check('Omarchy: no window buttons in a Hyprland tile', !now.controls, JSON.stringify(now))
    check('Omarchy: no drag area in a Hyprland tile', now.drag === 0, JSON.stringify(now))
    const wide = await panels(page, 'Omarchy')
    check('Omarchy: a wide tile keeps File, View and Help', wide.fileMenu && !wide.menuButton, JSON.stringify(wide))
    await resize(page, 400, 700)
    const narrow = await look(page)
    check('Omarchy: a quarter tile folds File, View and Help into one button', narrow.menuButton && !narrow.fileMenu, JSON.stringify(narrow))
    check('Omarchy: in a quarter tile the panel asked for in a wider one gives way too', !narrow.left && !narrow.right, JSON.stringify(narrow))
    await page.getByRole('button', { name: /Show inspector/ }).click()
    await page.waitForTimeout(200)
    const asked = await look(page)
    check('Omarchy: a panel asked for in the quarter tile shows there', asked.right && !asked.left, JSON.stringify(asked))
  } finally {
    await done(browser, logs)
  }
}

// Another Linux desktop: the same sizing, with the window buttons and the drag area.
{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 1050 } })
  try {
    await start(page)
    await openDoc(page)
    const now = await look(page)
    check('Linux: the window buttons stay', now.controls, JSON.stringify(now))
    check('Linux: the drag area stays', now.drag > 0, JSON.stringify(now))
    await panels(page, 'Linux')
    await resize(page, 480, 700)
    const narrow = await look(page)
    check('Linux: a narrow window folds File, View and Help into one button', narrow.menuButton && !narrow.fileMenu && narrow.controls, JSON.stringify(narrow))
  } finally {
    await done(browser, logs)
  }
}

// macOS: the traffic lights and the menu bar are the system's, the same panels.
{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 1050 } })
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'platform', { get: () => 'MacIntel', configurable: true }))
  try {
    await start(page)
    await openDoc(page)
    const now = await look(page)
    check("macOS: the system's chrome", now.mac && !now.controls && !now.fileMenu, JSON.stringify(now))
    await panels(page, 'macOS')
  } finally {
    await done(browser, logs)
  }
}

// Windows: File, View and Help left of the tabs and the window buttons at the right, in one strip.
{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 1050 } })
  await page.addInitScript(() => Object.defineProperty(Navigator.prototype, 'platform', { get: () => 'Win32', configurable: true }))
  try {
    await start(page)
    await openDoc(page)
    const now = await look(page)
    check('Windows: menus and window buttons in the tab strip', !now.mac && now.controls && now.fileMenu && now.drag > 0, JSON.stringify(now))
    const order = await page.evaluate(() => {
      const left = (sel) => document.querySelector(sel)?.getBoundingClientRect().left ?? -1
      const close = document.querySelector('.window-close')?.getBoundingClientRect()
      return { menus: left('.app-menubar'), home: left('.tab-home'), closeRight: close && Math.round(window.innerWidth - close.right), closeTop: close && Math.round(close.top) }
    })
    check('Windows: the menus sit left of the Writan tab', order.menus >= 0 && order.menus < order.home, JSON.stringify(order))
    check('Windows: Close is flush with the top right corner', order.closeRight === 0 && order.closeTop === 0, JSON.stringify(order))
    await panels(page, 'Windows')
    await resize(page, 480, 700)
    const narrow = await look(page)
    check('Windows: a narrow window folds File, View and Help into one button', narrow.menuButton && !narrow.fileMenu && narrow.controls, JSON.stringify(narrow))
  } finally {
    await done(browser, logs)
  }
}

// Speaker notes give way to the slide in a short window, until they're asked for there.
{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 520 } })
  try {
    await start(page)
    await open(page, resolve(import.meta.dirname, '../samples/L1-layout-check.pptx'))
    await page.locator('.pptx-canvas, .canvas').first().waitFor()
    await page.waitForTimeout(1500)
    const notes = () => page.locator('.notes-pane').count()
    check('a short window hides the speaker notes', (await notes()) === 0)
    await page.getByRole('button', { name: /Show speaker notes/ }).click()
    await page.waitForTimeout(200)
    check('asking for them shows them there', (await notes()) === 1)
    await page.getByRole('button', { name: /Hide speaker notes/ }).click()
    await resize(page, 950, 1050)
    check('a tall window shows them again', (await notes()) === 1)
  } finally {
    await done(browser, logs)
  }
}

// The tab in front stays readable in the narrowest window, beside the window buttons.
{
  const { browser, page, logs } = await launch({ viewport: { width: 480, height: 700 } })
  try {
    await start(page)
    await openDoc(page)
    const tab = await page.evaluate(() => {
      const t = document.querySelector('.tabs-scroll .tab.active')?.getBoundingClientRect()
      const bar = document.querySelector('.titlebar').getBoundingClientRect()
      const box = document.querySelector(".tabs-scroll").getBoundingClientRect()
      return t && { width: Math.round(t.width), inside: t.left >= box.left - 1 && t.right <= box.right + 1, overflow: document.querySelector('.titlebar').scrollWidth > bar.width + 1 }
    })
    check('480 wide: the tab in front shows whole, at least 72 pixels wide', tab && tab.width >= 72 && tab.inside, JSON.stringify(tab))
    check('480 wide: the tab bar fits the window', tab && !tab.overflow, JSON.stringify(tab))
  } finally {
    await done(browser, logs)
  }
}

// Writan's default window with a folder open keeps both panels beside the folder's sidebar.
{
  const init = () => {
    window.__fsFake = { list: () => [{ name: 'notes.md', path: '/size-probe/notes.md', isDir: false }], isDir: (p) => p === '/size-probe' }
    localStorage.setItem('workspace.folder', JSON.stringify({ root: '/size-probe', visible: true }))
  }
  const { browser, page, logs } = await launch({ viewport: { width: 1320, height: 860 }, init })
  try {
    await start(page)
    await openDoc(page)
    const now = await look(page)
    const folder = await page.evaluate(() => [...document.querySelectorAll('.explorer, [class*=explorer]')].some((el) => el.getBoundingClientRect().width > 100))
    check('the default window with a folder open keeps both panels', folder && now.left && now.right && now.canvas >= 560, JSON.stringify({ folder, ...now }))
  } finally {
    await done(browser, logs)
  }
}
