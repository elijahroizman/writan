// Why a Word page is blank or ends early, in a sample built by tests/stress/gen/layout-check-samples.py:
// the Check block and a right-click on the gap say the same, the button closes it, and one undo
// takes that back. SHOTS=dir saves screenshots of both, in light and dark and in a small window.
import { resolve } from 'node:path'
import { check, done, launch, open, settled, shot, start } from './harness.mjs'

const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })

const block = () => page.locator('.view[data-active=true] section').filter({ has: page.locator('.section-title', { hasText: /^Check$/ }) })
const gaps = () => block().locator('.check-item').filter({ hasText: /is blank because|ends early because/ })
const pages = () => page.evaluate(() => window.__docxEditor.sizes.length)
const said = () => gaps().locator('.check-text').allInnerTexts()
const menu = () => page.locator('.menu')

/** Right-clicks a page, from 0, this far down it. */
async function rightClick(n, down) {
  await page.evaluate(([n, down]) => {
    const e = window.__docxEditor
    const scroller = document.querySelector('.view[data-active=true] .docx-viewport')
    for (let i = 0; i < 3; i++) {
      const box = scroller.getBoundingClientRect()
      const middle = [box.left + box.width / 2, box.top + box.height / 2]
      const at = e.pagePoint(...middle)
      const sizes = JSON.parse(e.doc.layout())
      let by = down - at.y
      for (let k = at.page; k < n; k++) by += sizes[k][1]
      for (let k = n; k < at.page; k++) by -= sizes[k][1]
      scroller.scrollTop += by
    }
  }, [n, down])
  const spot = await settled(
    () =>
      page.evaluate(([n, down]) => {
        const e = window.__docxEditor
        const box = document.querySelector('.view[data-active=true] .docx-viewport').getBoundingClientRect()
        const x = box.left + box.width / 2
        for (let y = box.top + 5; y < box.bottom - 5; y += 4) {
          const at = e.pagePoint(x, y)
          if (at.page === n && Math.abs(at.y - down) < 8) return { x, y }
        }
        return null
      }, [n, down]),
    (s) => !!s,
  )
  await page.mouse.click(spot.x, spot.y, { button: 'right' })
}

const closeMenu = async () => {
  await page.keyboard.press('Escape')
  await menu().waitFor({ state: 'detached' })
}

async function looks(name) {
  const dir = process.env.SHOTS
  if (!dir) return
  for (const theme of ['light', 'dark']) {
    await page.evaluate((theme) => window.__workspace.useWorkspace.setState({ theme, themeMode: theme }), theme)
    await page.waitForTimeout(150)
    await shot(page, `${dir}/${name}-${theme}.png`)
  }
  await page.evaluate(() => window.__workspace.useWorkspace.setState({ theme: 'light', themeMode: 'light' }))
}

try {
  await start(page)
  await open(page, resolve(import.meta.dirname, '../samples/L1-page-gaps.docx'))
  await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.progressive)

  // Asked before the code for it is here.
  await rightClick(2, 400)
  await menu().waitFor()
  const first = await menu().innerText()
  check('a right-click on a blank page says why', /Page 3 is blank because of an extra page break\.\s+Remove the page break\s+Go to it/.test(first), first)
  await looks('menu-blank')
  await closeMenu()

  await block().scrollIntoViewIfNeeded()
  await block().getByRole('button', { name: 'Check layout' }).click()
  await gaps().first().waitFor()
  const all = (await said()).map((t) => t.replace(/\s+/g, ' ').replace(/\d+ paragraphs/, 'N paragraphs'))
  check(
    'the check lists each, in order',
    JSON.stringify(all) ===
      JSON.stringify([
        'Page 1 Page 1 ends early because N paragraphs are set to “Keep with next”.',
        'Page 3 Page 3 is blank because of an extra page break.',
        'Page 4 Page 4 ends early because of a page break.',
        'Page 7 Page 7 is blank because the empty paragraph after the table didn’t fit on page 6.',
      ]),
    JSON.stringify(all),
  )
  await gaps().last().scrollIntoViewIfNeeded()
  await looks('check')

  await rightClick(0, 860)
  await menu().waitFor()
  check('a right-click on a gap says the same', /^Page 1 ends early because \d+ paragraphs are set to “Keep with next”\./.test(await menu().innerText()))
  await looks('menu-gap')
  await closeMenu()
  await rightClick(3, 700)
  await menu().waitFor()
  const buttons = await menu().getByRole('menuitem').allInnerTexts()
  check('a break someone put there is only explained', buttons[0] === 'Go to it' && !buttons.some((b) => /Remove|Delete|Turn/.test(b)), buttons.join(', '))
  await closeMenu()
  await rightClick(3, 110)
  await page.waitForTimeout(200)
  check('a right-click on text says nothing of it', !/ends early/.test((await menu().count()) ? await menu().innerText() : ''))
  if (await menu().count()) await closeMenu()

  // Each button, and one undo for it.
  const was = await pages()
  await gaps().filter({ hasText: 'extra page break' }).getByRole('button', { name: 'Remove the page break' }).click()
  await settled(pages, (n) => n === was - 1)
  check('the button takes the blank page away', (await pages()) === was - 1 && !(await said()).some((t) => /extra page break/.test(t)))
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  check('one undo brings it back', (await pages()) === was)

  // While typing in a text box on another page.
  const inBox = await page.evaluate(() => {
    const e = window.__docxEditor
    e.run({ cmd: 'goTo', path: [0] })
    e.run({ cmd: 'shape', draft: { do: 'insert' } })
    return e.state.textBox
  })
  await settled(said, (t) => t.length === 3)
  await gaps().filter({ hasText: 'extra page break' }).getByRole('button', { name: 'Remove the page break' }).click()
  check('the button works from a text box too', inBox && (await settled(pages, (n) => n === was - 1)) === was - 1, `in the box: ${inBox}`)
  for (let i = 0; i < 2; i++) await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  await settled(said, (t) => t.length === 4)

  await rightClick(6, 400)
  await menu().getByRole('menuitem', { name: 'Shrink the paragraph' }).click()
  check('the menu’s button does too', (await settled(pages, (n) => n === was - 1)) === was - 1)
  await rightClick(0, 860)
  await menu().getByRole('menuitem', { name: 'Turn it off' }).click()
  const left = await settled(async () => (await said()).join(' '), (t) => !/Page 1 ends early/.test(t) && !/Page 7/.test(t))
  check('and the check’s list follows', !/Page 1 ends early|Page 7/.test(left) && /Page 3 is blank/.test(left), left)
  if (process.env.SHOTS) {
    await page.setViewportSize({ width: 820, height: 600 })
    await page.waitForTimeout(600) // The zoom fits the page to the window.
    await rightClick(2, 300)
    await menu().waitFor()
    await looks('menu-small')
    await closeMenu()
  }
} finally {
  await done(browser, logs)
}
