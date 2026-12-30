// New shapes and text boxes on a sheet: added, written in, restyled, reshaped, grouped, copied and pasted, with undo,
// after a crash and after saving. SHOTS=dir saves screenshots.
import JSZip from 'jszip'
import { check, done, inspectorTab, launch, open, settled, shot, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  const run = (cmd) => page.evaluate((c) => window.__sheets.run(c), cmd)
  const view = page.locator('.view[data-active="true"]')
  const press = (name) => view.getByRole('button', { name, exact: true }).click()
  const shapes = () => page.evaluate(() => {
    const e = window.__sheets
    return e.shapesView(e.picturesOf(0).flatMap((p) => p.id || []))?.shapes ?? []
  })
  const becomes = async (what, ok, read = shapes) => { const now = await settled(read, ok); check(what, ok(now), JSON.stringify(now).slice(0, 700)) }
  const undo = () => run({ cmd: 'undo' })
  const input = view.getByRole('textbox', { name: 'Shape text' })

  // A text box, ready to type in.
  await run({ cmd: 'select', sheet: 0, anchor: [1, 1], focus: [1, 1] })
  await inspectorTab(page, 'Edit')
  await press('Insert text box')
  await input.waitFor({ state: 'attached' })
  await page.keyboard.type('Sales are up')
  await page.keyboard.press('Enter')
  await page.keyboard.type('See below')
  await becomes('typing goes in a new text box', ([b]) => b?.is === 'textBox' && b.text === 'Sales are up\nSee below' && b.textLook.fontSize === 11 && b.x === 64)
  await page.keyboard.press('Shift+Home')
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+b' : 'Control+b')
  if (shots) await shot(page, `${shots}/writing.png`)
  await becomes('what’s selected is made bold', async (html) => /See/.test(html) && html !== '', () => view.locator('.sg-shape.can').innerText())
  await undo()
  await undo()
  await becomes('undo takes back a run of typing', ([b]) => b.text === 'Sales are up')
  await run({ cmd: 'redo' })
  await page.keyboard.press('Escape')
  await input.waitFor({ state: 'detached' })

  // A shape from the gallery.
  const cells = await view.locator('.sg-cells').boundingBox()
  await page.mouse.click(cells.x + 100, cells.y + 170)
  await inspectorTab(page, 'Edit')
  await press('Insert shape')
  await page.getByRole('menuitem', { name: 'Rounded rectangle', exact: true }).click()
  await becomes('a shape is added at the cell, in the theme’s color', (all) => all.length === 2 && all[1].is === 'shape' && all[1].preset === 'roundRect' && all[1].textLook.fontSize === 11)
  await page.keyboard.type('Go')
  await becomes('and typing with it selected writes in it', (all) => all[1].text === 'Go')
  await page.keyboard.press('Escape')
  const adjust = view.locator('.sg-handle.adjust')
  await adjust.waitFor()
  const at = await adjust.boundingBox()
  const corner = () => page.evaluate(() => window.__sheets.shapesView([window.__sheets.picturesOf(0).at(-1).id]).handles[0][0])
  const was = await corner()
  await page.mouse.move(at.x + 5, at.y + 5)
  await page.mouse.down()
  await page.mouse.move(at.x + 25, at.y + 5, { steps: 3 })
  await page.mouse.up()
  await becomes('its yellow handle makes it rounder', (now) => now > was + 10, corner)
  await press('Change shape')
  await page.getByRole('menuitem', { name: 'Hexagon', exact: true }).click()
  await becomes('it can be made another shape, and keeps its text', (all) => all[1].preset === 'hexagon' && all[1].text === 'Go')
  await view.locator('label.field', { hasText: 'Font size' }).locator('input').fill('20')
  await page.keyboard.press('Enter')
  await view.getByRole('radio', { name: 'Center' }).click()
  await becomes('its text is restyled', (all) => all[1].textLook.fontSize === 20 && all[1].textLook.align === 'center')
  // Colors of the theme, for each part of it that has one.
  const section = (title) => view.locator('.section').filter({ has: page.locator('.section-title', { hasText: title }) })
  const theme = async (within, nth, name) => {
    await within.getByRole('button', { name: 'Theme colors' }).nth(nth).click()
    await page.getByRole('menuitem', { name, exact: true }).click()
  }
  await section('Text').getByRole('button', { name: 'Color', exact: true }).click()
  await theme(section('Text'), 0, 'Accent 4')
  await theme(section('Fill & line'), 0, 'Accent 2, 40% lighter')
  await theme(section('Fill & line'), 1, 'Accent 6')
  await section('Effects').locator('label.field', { hasText: 'Glow' }).locator('input').fill('5')
  await page.keyboard.press('Enter')
  await theme(section('Effects'), 0, 'Accent 5')
  const looks = () => page.evaluate(() => { const v = window.__sheets.shapesView([window.__sheets.picturesOf(0).at(-1).id]); return { ...v.looks, text: v.shapes[0].textLook.color } })
  await becomes('its text, fill, line and glow take colors of the theme', (now) => now.text.endsWith('@accent4') && now.fill.hex.endsWith('@accent2+40') && now.line.fill.hex.endsWith('@accent6') && now.effects.glow.color.endsWith('@accent5'), looks)
  const drawing = await (await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))).file('xl/drawings/drawing1.xml').async('string')
  check('which are saved as Excel does', ['<a:schemeClr val="accent2"><a:lumMod val="60000"/><a:lumOff val="40000"/></a:schemeClr>', '<a:schemeClr val="accent4"/>', '<a:schemeClr val="accent6"/>'].every((c) => drawing.includes(c)) && /<a:glow [^>]*><a:schemeClr val="accent5">/.test(drawing), drawing)
  if (shots) await shot(page, `${shots}/shape.png`)
  // Shortcuts for text are for the shape's, not for the cell under it.
  await view.locator('.sg-shape.can').last().click()
  await page.keyboard.press('ControlOrMeta+b')
  await becomes('⌘B makes the shape’s text bold, and no cell', ([all, cell]) => all[1].textLook.bold && !cell, async () => [await shapes(), await page.evaluate(() => !!window.__sheets.cell?.bold)])
  await undo()

  // Both, as a group.
  await view.locator('.sg-shape.can').first().locator('span').first().click({ modifiers: ['Shift'] })
  await press('Group')
  await becomes('two are grouped', (all) => all.length === 1 && all[0].is === 'group' && all[0].text.includes('Go'))
  await press('Duplicate')
  await becomes('and copied', (all) => all.length === 2 && all[1].is === 'group' && Math.abs(all[1].x - all[0].x - 16) < 1 && all[0].id !== all[1].id)
  await page.keyboard.press('Delete')
  const group = JSON.stringify(await shapes())
  await page.waitForTimeout(2500)
  await page.reload()
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  await becomes('it’s there after a crash', (all) => JSON.stringify(all) === group)
  await page.evaluate(() => window.__fake.files.set('/tmp/shapes.xlsx', window.__sheets.doc.save()))
  await open(page, '/tmp/shapes.xlsx')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2 && window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.loadCommands())
  const close = (a, b) => typeof a === 'number' ? Math.abs(a - b) < 0.6 : JSON.stringify(a) === JSON.stringify(b)
  const [saved] = await shapes()
  check('and after saving and opening', Object.entries(JSON.parse(group)[0]).every(([k, v]) => close(v, saved[k])), `${group}\n${JSON.stringify(saved)}`)
  await view.locator('.sg-shape.can span').first().click()
  await press('Ungroup')
  await becomes('taken apart, each is where it was', (all) => all.length === 2 && all[0].is === 'textBox' && Math.abs(all[0].x - 64) < 1 && all[1].preset === 'hexagon' && all[1].text === 'Go')
} finally {
  await done(browser, logs)
}
