// Omarchy: Hyprland tiles the window, so the tab strip draws no window buttons and no drag area,
// and in a narrow tile a side panel gives way to the document (src/state/tileFit.ts). On other
// Linux desktops the window buttons and both panels stay.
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
      fileMenu: [...document.querySelectorAll('.linux-menu-button')].some((b) => b.textContent === 'File'),
      menuButton: !!document.querySelector('.linux-menu-button[aria-label="Menu"]'),
    }
  })
const openDoc = async (page) => {
  await open(page, docx)
  await page.locator('.pane.right').first().waitFor()
  await page.waitForTimeout(300)
}

{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 1050 }, init: () => (window.__writanOmarchy = true) })
  try {
    await start(page)
    await openDoc(page)
    let now = await look(page)
    check('no window buttons in a Hyprland tile', !now.controls, JSON.stringify(now))
    check('no drag area in a Hyprland tile', now.drag === 0, JSON.stringify(now))
    check('a half tile keeps one panel, the inspector', now.right && !now.left, JSON.stringify(now))
    check('the document keeps at least 640 pixels', now.canvas >= 640, JSON.stringify(now))

    await page.getByRole('button', { name: /Show sidebar/ }).click()
    await page.waitForTimeout(200)
    now = await look(page)
    check('asking for the sidebar shows it in place of the inspector', now.left && !now.right, JSON.stringify(now))

    await page.setViewportSize({ width: 1600, height: 1000 })
    await page.waitForTimeout(300)
    now = await look(page)
    check('a wide tile shows both panels', now.left && now.right, JSON.stringify(now))
    check('a wide tile keeps File, View and Help', now.fileMenu && !now.menuButton, JSON.stringify(now))

    await page.setViewportSize({ width: 560, height: 700 })
    await page.waitForTimeout(300)
    now = await look(page)
    check('a narrow tile folds File, View and Help into one button', now.menuButton && !now.fileMenu, JSON.stringify(now))
    check('a narrow tile shows only the panel asked for last', now.left && !now.right, JSON.stringify(now))
  } finally {
    await done(browser, logs)
  }
}

{
  const { browser, page, logs } = await launch({ viewport: { width: 950, height: 1050 } })
  try {
    await start(page)
    await openDoc(page)
    const now = await look(page)
    check('other Linux desktops keep the window buttons', now.controls, JSON.stringify(now))
    check('other Linux desktops keep the drag area', now.drag > 0, JSON.stringify(now))
    check('other Linux desktops keep both panels', now.left && now.right, JSON.stringify(now))
  } finally {
    await done(browser, logs)
  }
}
