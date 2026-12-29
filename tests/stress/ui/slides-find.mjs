// Find and replace in a presentation, in the find box: words that are half bold, on the slide and in a table, and
// speaker notes, which come up when a match is in them, also in a short window.
// node tests/stress/ui/slides-find.mjs   (ENGINE=webkit for WebKit)
import { check, done, launch, settled, start } from './harness.mjs'

const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 640 } })
const run = (cmd) => page.evaluate((cmd) => window.__slides.run(cmd), cmd)
const count = () => page.locator('.find-bar .count').innerText()
const notes = page.getByRole('textbox', { name: 'Speaker notes' })
try {
  await start(page)
  await page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  const [title, table] = await page.evaluate(() => {
    const e = window.__slides
    const title = e.elements[0].id
    e.run({ cmd: 'insertTable', rows: 2, cols: 2 })
    const table = e.elements.find((x) => x.type === 'table').id
    for (const [id, path] of [[title, [0]], [table, [0, 1, 1, 0]]]) {
      e.run({ cmd: 'beginEdit', id: Number(id), x: null, y: null })
      if (id === table) for (let i = 0; i < 3; i++) e.run({ cmd: 'tab', shift: false })
      e.run({ cmd: 'insertText', text: 'The budget' })
      e.run({ cmd: 'selectText', id: Number(id), anchor: [path, 7], focus: [path, 10] })
      e.run({ cmd: 'textStyle', patch: { bold: true } })
      e.run({ cmd: 'endEdit' })
    }
    e.run({ cmd: 'notes', index: 0, text: `${'Say hello.\n'.repeat(12)}Then the budget` })
    e.run({ cmd: 'notes', index: 1, text: 'No budget here' })
    return [title, table]
  })
  const at = () => page.evaluate(() => [window.__slides.state.active, window.__slides.state.frames.join()])

  await page.keyboard.press('ControlOrMeta+h')
  await page.getByRole('textbox', { name: 'Find', exact: true }).fill('budget')
  check('half-bold words in a box and a table are found, and notes', (await count()) === '1 of 4', await count())
  check('the notes stay hidden for a match on the slide', !(await notes.isVisible()))
  const replace = page.getByRole('button', { name: 'Replace', exact: true }).last()
  await page.getByRole('textbox', { name: 'Replace with' }).fill('budgets')
  await replace.click()
  check('new text that has the old in it is passed over', (await at()).join() === `0,${table}`, (await at()).join())
  await run({ cmd: 'undo' })
  await page.getByRole('button', { name: /^Previous \(/ }).click()
  await page.getByRole('textbox', { name: 'Replace with' }).fill('plan')
  await replace.click()
  check('replacing goes on to the next', (await at()).join() === `0,${table}`, (await at()).join())
  await replace.click()
  const texts = await page.evaluate((ids) => ids.map((id) => window.__slides.elements.find((e) => e.id === id).text), [title, table])
  check('both are replaced', texts.every((t) => t.includes('The plan')), texts.join('|'))
  await notes.waitFor()
  check('a match in the notes shows them, with nothing picked on the slide', (await at()).join() === '0,', (await at()).join())
  const below = await settled(() => notes.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop), (v) => v < 12)
  check('scrolled to the words', below < 12, `${below}`)

  await page.evaluate(() => (document.querySelector('.app').dataset.focus = ''))
  check('also in focus mode', await notes.isVisible())
  await page.evaluate(() => delete document.querySelector('.app').dataset.focus)
  // The slide moves away while the find box is open.
  await run({ cmd: 'moveSlide', from: 0, to: 1 })
  await replace.click()
  const first = await page.evaluate(() => window.__slides.slides.map((s) => s.notes.includes('budget')).join())
  check('replaced there, though the slide has moved', first === 'true,false', first)
  await run({ cmd: 'undo' })
  await run({ cmd: 'undo' })
  await page.getByRole('textbox', { name: 'Find', exact: true }).fill('budge')
  await page.getByRole('textbox', { name: 'Find', exact: true }).fill('budget')
  await replace.click()
  const next = await settled(() => notes.inputValue(), (v) => v === 'No budget here')
  check('after which it goes to the next slide’s notes', (await at())[0] === 1 && next === 'No budget here', next)
  await page.getByRole('button', { name: 'All', exact: true }).click()
  const left = await settled(() => notes.inputValue(), (v) => v === 'No plan here')
  check('all are replaced', left === 'No plan here' && (await count()) === 'No results', left)
  await run({ cmd: 'undo' })
  check('and one undo takes back one', (await page.evaluate(() => window.__slides.slides.map((s) => s.notes.includes('budget')))).join() === 'false,true')

  // Two new slides with the same ids on them.
  await run({ cmd: 'addSlide', after: 1, layout: null })
  await run({ cmd: 'insertTextBox' })
  await run({ cmd: 'insertText', text: 'Quarter' })
  await run({ cmd: 'endEdit' })
  await run({ cmd: 'duplicateSlides', indexes: [2] })
  await page.getByRole('textbox', { name: 'Find', exact: true }).fill('quarter')
  await page.getByRole('button', { name: /^Next \(/ }).click()
  await run({ cmd: 'moveSlide', from: 3, to: 2 })
  await replace.click()
  const which = await page.evaluate(() => [2, 3].map((i) => JSON.parse(window.__slides.doc.elements(i)).at(-1).text).join())
  check('of a new slide and its copy, the one the match was on changes', which === 'plan,Quarter', which)
} finally {
  await done(browser, logs)
}
