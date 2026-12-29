// Alt text in the sidebar of Word, PowerPoint and Excel: typed, marked decorative, undone, and there
// after saving and reopening.
import { launch, start, check, done, settled } from './harness.mjs'

const { browser, page, logs } = await launch()
const view = page.locator('.view[data-active="true"]')
const box = view.getByRole('textbox', { name: 'Alt text' })
const decorative = view.getByRole('switch', { name: 'Decorative' })
const open = (kind) => page.evaluate((k) => window.__workspace.useWorkspace.getState().newDocument(k), kind)
const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAYAAACNMs+9AAAAFUlEQVR42mNk+M9Qz0AEYBxVSF+FAAhKDveksOjmAAAAAElFTkSuQmCC'

/** Whether the box comes to say this, a moment after the engine does. */
const says = async (text) => (await settled(() => box.inputValue(), (v) => v === text)) === text

/** Types alt text, marks it decorative and takes that back, with `now` reading it from the engine. */
async function tries(app, now, undo) {
  await box.fill('A red square ')
  let alt = await settled(now, (a) => a?.text === 'A red square')
  check(`${app}: what's typed is its alt text, without the last space`, alt?.text === 'A red square' && (await box.inputValue()) === 'A red square ', JSON.stringify(alt))
  await decorative.click()
  alt = await settled(now, (a) => a?.decorative)
  check(`${app}: decorative takes the text away`, alt?.decorative && !alt.text && (await says('')) && (await box.isDisabled()), JSON.stringify(alt))
  await undo()
  alt = await settled(now, (a) => a?.text === 'A red square')
  check(`${app}: undo brings it back`, alt?.text === 'A red square' && !alt.decorative && (await says('A red square')), JSON.stringify(alt))
}

/** Opens what the engine saves in a tab of its own. */
const reopen = (engine, name) =>
  page.evaluate(
    ([engine, name]) => {
      const bytes = window[engine].save()
      window[engine] = undefined
      window.__workspace.useWorkspace.getState().openUnsaved(bytes, name)
    },
    [engine, name],
  )

try {
  await start(page)

  await open('docx')
  await page.waitForFunction(() => window.__docxEditor)
  const word = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
  await word({ cmd: 'insertText', text: 'x' })
  check('Word: there’s no alt text to give to text', (await box.count()) === 0)
  await page.evaluate((png) => {
    const e = window.__docxEditor
    e.doc.insertImage(Uint8Array.from(atob(png), (c) => c.charCodeAt(0)), 'image/png', 80, 80)
    e.refresh()
  }, PNG)
  const pick = () => word({ cmd: 'select', anchor: [[0], 1], focus: [[0], 2] })
  await pick()
  await tries('Word', () => page.evaluate(() => window.__docxEditor.state.alt), () => word({ cmd: 'undo' }))
  await reopen('__docxEditor', 'alt.docx')
  await page.waitForFunction(() => window.__docxEditor)
  await pick()
  check('Word: it’s there after saving and reopening', (await settled(() => box.inputValue().catch(() => ''), (v) => !!v)) === 'A red square')

  // A table's, from anywhere in it.
  await word({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
  await word({ cmd: 'insertTable', rows: 2, cols: 2 })
  await view.getByRole('button', { name: 'Alt text' }).click()
  check('Word: a table can’t be decorative', (await decorative.count()) === 0)
  await box.fill('Who does what')
  check('Word: a table has alt text', (await settled(() => page.evaluate(() => window.__docxEditor.state.alt?.text), (t) => !!t)) === 'Who does what')

  await open('pptx')
  await page.waitForFunction(() => window.__slides?.slides?.length)
  const deck = (cmd) => page.evaluate((c) => window.__slides.run(c), cmd)
  const id = Number(await deck({ cmd: 'insertShape', preset: 'rect' }))
  await view.getByRole('button', { name: 'Alt text' }).click()
  const el = () => page.evaluate((id) => window.__slides.elements.find((x) => x.id === String(id))?.alt, id)
  await tries('PowerPoint', el, () => deck({ cmd: 'undo' }))
  // The text is kept when something else is clicked before the pause that keeps it.
  await box.fill('Changed')
  const other = Number(await page.evaluate((id) => window.__slides.elements.find((x) => x.id !== String(id)).id, id))
  const at = await page.evaluate((id) => {
    const s = window.__slides
    const x = s.elements.find((x) => x.id === String(id))
    const r = document.querySelector('.view[data-active="true"] .sc-slide').getBoundingClientRect()
    return { x: r.left + ((x.x + 8) / s.width) * r.width, y: r.top + ((x.y + 8) / s.height) * r.height }
  }, other)
  await page.mouse.click(at.x, at.y)
  const [mine, others] = [await el(), await page.evaluate((id) => window.__slides.elements.find((x) => x.id === String(id)).alt, other)]
  check('PowerPoint: a click elsewhere keeps what was typed, on the right shape', mine.text === 'Changed' && !others.text, JSON.stringify([mine, others]))
  await reopen('__slides', 'alt.pptx')
  await page.waitForFunction(() => window.__slides?.slides?.length)
  check('PowerPoint: it’s there after saving and reopening', (await el())?.text === 'Changed')

  await open('xlsx')
  await page.waitForFunction(() => window.__sheets)
  await page.evaluate(async () => {
    const s = window.__sheets
    await s.loadCommands()
    s.run({ cmd: 'paste', sheet: 0, range: { r0: 0, c0: 0, r1: 0, c1: 0 }, text: 'Month\tSpent\nMay\t5\nJune\t8' })
    s.run({ cmd: 'addChart', sheet: 0, range: { r0: 0, c0: 0, r1: 2, c1: 1 }, kind: 'column' })
  })
  await page.evaluate(() => {
    const s = window.__sheets
    s.run({ cmd: 'createTable', sheet: 0, range: { r0: 0, c0: 0, r1: 2, c1: 1 } })
    s.run({ cmd: 'select', sheet: 0, anchor: [1, 0], focus: [1, 0] })
  })
  await view.getByRole('button', { name: 'Alt text' }).click()
  await box.fill('Spending by month')
  check('Excel: a table has alt text', (await settled(() => page.evaluate(() => JSON.parse(window.__sheets.doc.tables(0))[0].alt.text), (t) => !!t)) === 'Spending by month' && (await decorative.count()) === 0)
  await view.locator('.sg-chart').first().click()
  await tries('Excel', () => page.evaluate(() => window.__sheets.chartsOf(0)[0].alt), () => page.evaluate(() => window.__sheets.run({ cmd: 'undo' })))
  await reopen('__sheets', 'alt.xlsx')
  await page.waitForFunction(() => window.__sheets)
  check('Excel: it’s there after saving and reopening', (await page.evaluate(() => window.__sheets.chartsOf(0)[0]?.alt.text)) === 'A red square')
  // Closing right after typing counts it as a change, so it's asked about.
  await page.evaluate(() => {
    window.__sheets.run({ cmd: 'markSaved' })
    const ws = window.__workspace.useWorkspace.getState()
    ws.markDirty(ws.activeId, false)
  })
  await view.locator('.sg-chart').first().click()
  await box.fill('A blue square')
  void page.evaluate(() => window.__workspace.useWorkspace.getState().closeTab()).catch(() => {})
  await page.locator('[role=dialog], [role=alertdialog]').first().waitFor()
  check('Excel: what’s typed just before closing is a change to save', (await page.evaluate(() => window.__sheets.chartsOf(0)[0].alt.text)) === 'A blue square')
} finally {
  await done(browser, logs)
}
