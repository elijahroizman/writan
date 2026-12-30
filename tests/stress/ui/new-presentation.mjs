// New presentation makes a plain deck right away: a title slide and a content slide, no
// template gallery. The Templates button, the "from a template" items in the + menu, New… and
// the command palette are gone.
import { launch } from './harness.mjs'

const { browser, page, logs } = await launch()
const errors = []
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'ok' : 'FAIL'} ${name}${ok ? '' : ` — ${detail}`}`)
  if (!ok) errors.push(name)
}
const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
const typeIn = async (id, value) => {
  await run({ cmd: 'beginEdit', id: Number(id), x: null, y: null })
  await page.locator('.sc-input').focus()
  await page.keyboard.insertText(value)
  await run({ cmd: 'endEdit' })
}

try {
  await page.goto(process.env.WRITAN_URL ?? 'http://localhost:1420/')
  await page.waitForSelector('.home', { timeout: 30000 })

  // Home's New row makes the deck directly.
  await page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2, null, { timeout: 30000 })
  const plain = await page.evaluate(() => ({
    theme: window.__slides.theme, layoutCount: window.__slides.layouts.length, title: window.__slides.elements[0],
  }))

  const theme = page.getByRole('button', { name: 'Change theme', exact: true })
  const themeItems = page.getByRole('menu').getByRole('menuitem')
  const applyTheme = async (name) => {
    await page.getByRole('tab', { name: 'Document', exact: true }).click()
    await theme.click()
    await themeItems.getByText(name, { exact: true }).click()
    await page.waitForFunction((expected) => window.__slides.theme.name === expected, name === 'Default' ? plain.theme.name : name)
  }
  const addSlide = async (name) => {
    await page.getByRole('tab', { name: 'Edit', exact: true }).click()
    await page.getByRole('button', { name: 'Slide', exact: true }).click()
    await page.getByRole('menuitem', { name, exact: true }).click()
  }

  await applyTheme('Copper')
  await addSlide('Comparison')
  const comparison = await page.evaluate(() => window.__slides.elements.map((e) => e.id))
  const values = ['Evaluation', 'FirstOption', 'FirstBenefit', 'SecondOption', 'SecondBenefit']
  for (const [i, id] of comparison.entries()) await typeIn(id, values[i])
  const activeLayout = () => page.evaluate(() => {
    const deck = window.__slides
    return deck.layouts.find((l) => l.path === deck.slides[deck.state.active].layout)?.name
  })
  await applyTheme('Default')
  check('Default retains Comparison layout identity', await activeLayout() === 'Comparison')
  await applyTheme('Graphite')
  check('Graphite restores Comparison rather than Blank', await activeLayout() === 'Comparison')

} catch (e) {
  check('new presentation flow', false, e.message)
}

for (const l of logs) console.log(' ', l)
await browser.close()
process.exit(errors.length ? 1 : 0)
