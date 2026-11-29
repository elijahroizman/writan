// Several pictures opened at once: one tab with a sidebar listing them, each still its own file
// (edited and saved on its own), reordered by dragging, exported as one PDF that then opens, and
// reopened as one tab next launch. One picture on its own still opens as a plain tab.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, check, done, shot, TMP } from './harness.mjs'

const dir = join(TMP, 'image-set')
mkdirSync(dir, { recursive: true })

// Autosave off, so edits stay unsaved: export has to take them from the editor, and closing asks.
const { browser, page, logs } = await launch({
  viewport: { width: 1300, height: 900 },
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 2, kinds: {} } })),
})
try {
  await start(page)

  // Pictures of different sizes, so each PDF page shows which picture it came from.
  const sizes = { 'b.png': [200, 100], 'a.png': [120, 160], 'c10.png': [300, 90], 'c2.png': [80, 80] }
  const encoded = await page.evaluate(async (sizes) => {
    const out = {}
    const colors = ['#e33', '#3a3', '#33e', '#ea3']
    let i = 0
    for (const [name, [w, h]] of Object.entries(sizes)) {
      const c = document.createElement('canvas')
      c.width = w
      c.height = h
      const ctx = c.getContext('2d')
      ctx.fillStyle = colors[i++ % colors.length]
      ctx.fillRect(0, 0, w, h)
      ctx.fillStyle = '#fff'
      ctx.fillRect(4, 4, w / 3, h / 3)
      const blob = await new Promise((r) => c.toBlob(r, 'image/png'))
      const bytes = new Uint8Array(await blob.arrayBuffer())
      out[name] = btoa(String.fromCharCode(...bytes))
    }
    return out
  }, sizes)
  const paths = {}
  for (const [name, b64] of Object.entries(encoded)) {
    paths[name] = join(dir, name)
    writeFileSync(paths[name], Buffer.from(b64, 'base64'))
  }

  const state = () =>
    page.evaluate(() => {
      const ws = window.__workspace.useWorkspace.getState()
      return { tabs: ws.tabs.map((t) => ({ id: t.id, title: t.title, kind: t.kind, group: t.group ?? null, dirty: t.dirty, path: t.path })), activeId: ws.activeId }
    })
  const stripTabs = page.locator('.tab:not(.tab-home)')
  const items = page.locator('.view.image-set[data-active="true"] .image-set-item')

  // One picture alone: a plain tab, no sidebar.
  await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), paths['b.png'])
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 1)
  let s = await state()
  check('one picture opens as a plain tab', s.tabs[0].group === null && (await page.locator('.image-set').count()) === 0)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab())
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 0)

  // Four at once, as Finder hands them over: one tab, in name order, the first in front.
  await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths(p), [paths['b.png'], paths['a.png'], paths['c10.png'], paths['c2.png']])
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 4)
  s = await state()
  const group = s.tabs[0].group
  check('pictures opened together share a group', !!group && s.tabs.every((t) => t.group === group))
  check('they are in name order', s.tabs.map((t) => t.title).join() === 'a,b,c2,c10', s.tabs.map((t) => t.title).join())
  check('the first is in front', s.activeId === s.tabs[0].id)
  check('the tab bar shows one tab for them', (await stripTabs.count()) === 1 && (await stripTabs.first().locator('.tab-title').textContent()) === '4 images')
  await items.first().waitFor()
  check('the sidebar lists all four', (await items.count()) === 4)
  await page.locator('.view.image-set[data-active="true"] .image-set-item img').nth(0).waitFor()

  // Click the third: it comes to the front, still one tab.
  await items.nth(2).click()
  s = await state()
  check('clicking a thumbnail brings that picture to the front', s.activeId === s.tabs[2].id)
  check('still one tab in the tab bar', (await stripTabs.count()) === 1)

  // Turn c10 (300×90), so the PDF shows whether the edit went in.
  await items.nth(3).click()
  const turn = page.locator('.view.image-set[data-active="true"] .view[data-active="true"] [aria-label="Turn right"]')
  await turn.waitFor()
  await turn.click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.title === 'c10' && t.dirty))
  s = await state()
  check('an edit marks only that picture unsaved', s.tabs.filter((t) => t.dirty).map((t) => t.title).join() === 'c10')
  check('the group tab shows unsaved changes', await stripTabs.first().evaluate((el) => el.classList.contains('dirty')))
  // Its thumbnail redraws with the turn, while it's still the one being edited.
  const c10Thumb = items.nth(3).locator('img')
  await page.waitForFunction((el) => el.naturalWidth === 90 && el.naturalHeight === 300, await c10Thumb.elementHandle(), { timeout: 10000 }).catch(() => {})
  check('the edited picture’s thumbnail shows the edit', await c10Thumb.evaluate((el) => el.naturalWidth === 90 && el.naturalHeight === 300))
  const fits = await items.evaluateAll((els) =>
    els.every((el) => {
      const img = el.querySelector('img').getBoundingClientRect()
      const box = el.querySelector('.image-set-thumb').getBoundingClientRect()
      return img.top >= box.top - 0.5 && img.bottom <= box.bottom + 0.5
    }),
  )
  check('thumbnails stay inside their box, clear of the names', fits)

  // Drag the last (c10) above the first.
  const from = await items.nth(3).boundingBox()
  const to = await items.nth(0).boundingBox()
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2 - 20, { steps: 3 })
  await page.mouse.move(to.x + to.width / 2, to.y + 10, { steps: 8 })
  await page.mouse.up()
  s = await state()
  check('dragging a thumbnail reorders the pictures', s.tabs.map((t) => t.title).join() === 'c10,a,b,c2', s.tabs.map((t) => t.title).join())
  await shot(page, join(TMP, 'image-set.png'), '.view.image-set[data-active="true"]')

  // Export: saved where picked, opened in a tab, a page per picture in the sidebar's order, the
  // unsaved turn included.
  check('the turn is still unsaved when exporting', (await state()).tabs.find((t) => t.title === 'c10').dirty)
  const out = join(dir, 'Set.pdf')
  await page.evaluate((p) => (window.__fake.savePath = p), out)
  await page.locator('.view.image-set[data-active="true"] .image-set-footer button').click()
  await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p), out, { timeout: 60000 })
  const pdf = await page.evaluate((p) => {
    const bytes = window.__fake.files.get(p)
    return bytes ? new TextDecoder('latin1').decode(bytes) : ''
  }, out)
  check('the PDF was written', pdf.startsWith('%PDF'))
  const boxes = [...pdf.matchAll(/\/MediaBox\s*\[\s*([\d.]+)\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)\s*\]/g)].map((m) => [Math.round(+m[3] - +m[1]), Math.round(+m[4] - +m[2])])
  const pt = (px) => Math.max(72, Math.round((px * 72) / 96))
  // c10 is 300×90, turned to 90×300.
  const want = [[pt(90), pt(300)], [pt(120), pt(160)], [pt(200), pt(100)], [pt(80), pt(80)]]
  check('a page for each picture, in order, with the edit', JSON.stringify(boxes) === JSON.stringify(want), `${JSON.stringify(boxes)} vs ${JSON.stringify(want)}`)
  s = await state()
  const pdfTab = s.tabs.find((t) => t.path === out)
  check('the PDF opens in front, in a tab of its own', pdfTab?.kind === 'pdf' && s.activeId === pdfTab.id && !pdfTab.group)
  check('the tab bar has the pictures and the PDF', (await stripTabs.count()) === 2)

  // Closing the PDF, to the right of the group, goes back to the picture last in front there.
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.title === 'b').id)
  })
  await page.evaluate((p) => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.path === p).id)
    return ws.closeTab()
  }, out)
  s = await state()
  check('closing the tab beside the group goes back to its picture last in front', s.tabs.find((t) => t.id === s.activeId)?.title === 'b', s.tabs.find((t) => t.id === s.activeId)?.title)

  // Typing a picture's name in the save panel doesn't export over that picture.
  const typed = paths['a.png']
  await page.evaluate((p) => (window.__fake.savePath = p), typed)
  await page.locator('.view.image-set[data-active="true"] .image-set-footer button').click()
  await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === `${p}.pdf`), typed, { timeout: 60000 })
  const overwritten = await page.evaluate((p) => window.__fake.files.has(p), typed)
  check('a name with another extension gets .pdf added, and the picture is left alone', !overwritten)
  await page.evaluate((p) => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeTab(ws.tabs.find((t) => t.path === `${p}.pdf`).id)
  }, typed)

  // Closing the group with an unsaved picture, then Cancel: every picture stays open.
  const closing = page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeGroup(ws.tabs.find((t) => t.kind === 'image').group)
  })
  await page.getByRole('button', { name: 'Cancel' }).click()
  check('Cancel says the group stayed open', (await closing) === false)
  s = await state()
  check('Cancel leaves every picture open', s.tabs.filter((t) => t.kind === 'image').length === 4)

  // Saving the turned picture writes its own file, not the others.
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    ws.activate(ws.tabs.find((t) => t.title === 'c10').id)
  })
  const writesBefore = await page.evaluate(() => window.__fake.writes.length)
  const saved = await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  const written = await page.evaluate((n) => window.__fake.writes.slice(n).map((w) => w.path), writesBefore)
  check('saving writes that picture to its own file', saved && written.length === 1 && written[0] === paths['c10.png'], JSON.stringify(written))
  s = await state()
  check('only that picture is saved; the rest are still unchanged', s.tabs.every((t) => !t.dirty))

  // Next launch: the pictures come back as one tab, in their order. (The PDF was only written to
  // the fake file system, which a reload empties, so it doesn't come back.)
  await page.reload()
  await page.waitForFunction(() => window.__workspace && window.__workspace.useWorkspace.getState().tabs.filter((t) => t.kind === 'image').length === 4, null, { timeout: 30000 })
  s = await state()
  const pictures = s.tabs.filter((t) => t.kind === 'image')
  check('after a relaunch the pictures are one group again', pictures.length === 4 && !!pictures[0].group && pictures.every((t) => t.group === pictures[0].group))
  check('in the order they had', pictures.map((t) => t.title).join() === 'c10,a,b,c2', pictures.map((t) => t.title).join())
  check('the tab bar shows one tab for them', (await stripTabs.count()) === s.tabs.length - 3)

  // Closing the group's tab closes every picture in it.
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeGroup(ws.tabs.find((t) => t.kind === 'image').group)
  })
  s = await state()
  check('closing the group closes all its pictures', s.tabs.every((t) => t.kind !== 'image') && (await page.locator('.image-set').count()) === 0)
} finally {
  await done(browser, logs)
}
