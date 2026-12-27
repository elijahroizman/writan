// Table styles in Word documents: Word's own from the inspector, the parts of a table that have looks, and making,
// changing and deleting styles, in the saved file and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const section = page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^Table$/ }) })
const dialog = page.getByRole('dialog')
const saved = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const part = async (name) => (await JSZip.loadAsync(await saved())).file(`word/${name}.xml`).async('string')
const style = async (name) => new RegExp(`<w:style [^>]*><w:name w:val="${name}"/>.*?</w:style>`, 's').exec(await part('styles'))?.[0] ?? ''
/** The colors behind the page's cells. */
const fills = () => page.evaluate(() => [...document.querySelectorAll('.docx-page:not([hidden]) .docx-page-content .rc')].map((r) => getComputedStyle(r).backgroundColor))
const menu = async (item) => {
  await section.getByRole('button', { name: 'Change table styles' }).click()
  await page.getByRole('menuitem', { name: item }).click()
}

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await run({ cmd: 'insertTable', rows: 4, cols: 3 })
  for (const [i, t] of ['Dish', 'Size', 'Price', 'Soup', 'Large', '12.50', 'Noodles', 'Small', '9.00', 'Tea', 'Small', '3.00'].entries()) {
    if (i) await page.keyboard.press('Tab')
    await page.keyboard.type(t)
  }
  check('a new table is in Word’s own grid', (await part('document')).includes('<w:tblStyle w:val="TableGrid"/>') && (await section.getByRole('button', { name: 'Table style: Table Grid' }).isVisible()))

  // One of Word's.
  await section.getByRole('button', { name: /^Table style:/ }).click()
  const looks = section.getByRole('group', { name: 'Table styles' })
  await looks.getByRole('button', { name: 'Grid Table 4 Accent 1', exact: true }).click()
  await section.getByRole('button', { name: 'Table style: Grid Table 4 Accent 1' }).waitFor()
  check('Word’s styles are there to pick', (await looks.getByRole('button').count()) === 105 && (await fills()).includes('rgb(68, 114, 196)'), await fills())
  check('and go in the file as Word has them', /<w:tblStylePr w:type="firstRow">.*?w:fill="4472C4" w:themeFill="accent1"/s.test(await style('Grid Table 4 Accent 1')), await style('Grid Table 4 Accent 1'))
  await shot('table-picked')
  await section.getByLabel('Header row', { exact: true }).uncheck()
  check('a part’s look can be off', !(await fills()).includes('rgb(68, 114, 196)') && /<w:tblLook [^>]*w:firstRow="0"/.test(await part('document')), await fills())
  await section.getByLabel('Header row', { exact: true }).check()

  // One's own, from this one.
  await menu('New table style…')
  await dialog.getByLabel('Name').fill('Menu')
  await dialog.getByRole('button', { name: 'Header row' }).click()
  await dialog.getByRole('button', { name: 'Shading: Dark blue' }).click()
  await dialog.getByRole('button', { name: 'Center', exact: true }).click()
  await dialog.getByRole('button', { name: 'Whole table' }).click()
  await dialog.getByRole('button', { name: 'Border color: Red' }).click()
  await shot('table-dialog')
  await dialog.getByRole('button', { name: 'Create' }).click()
  await section.getByRole('button', { name: 'Table style: Menu' }).waitFor()
  check('a new style goes on the table', (await fills()).includes('rgb(31, 56, 100)'), await fills())
  const own = await style('Menu')
  check('and in the file, based on the one before', own.includes('<w:basedOn w:val="GridTable4-Accent1"/>') && /w:type="firstRow">.*?<w:jc w:val="center"\/>.*?w:fill="1F3864"/s.test(own) && own.includes('w:color="C00000"'), own)

  // Changed after it's opened again, and undone.
  const path = join(TMP, 'table-styles.docx')
  writeFileSync(path, await saved())
  await page.evaluate(() => void (window.__before = window.__docxEditor))
  await open(page, [path])
  await page.waitForFunction(() => window.__docxEditor && window.__docxEditor !== window.__before && window.__docxEditor.state.page.total)
  await page.locator('.docx-page:visible').first().waitFor()
  await page.locator('.docx-page-content:visible span', { hasText: 'Noodles' }).first().click()
  check('a reopened file has the style', await section.getByRole('button', { name: 'Table style: Menu' }).isVisible())
  await menu('Edit table style…')
  await dialog.getByRole('button', { name: 'Odd rows' }).click()
  await dialog.getByRole('button', { name: 'Shading: Light yellow' }).click()
  await dialog.getByRole('button', { name: 'Save' }).click()
  await dialog.waitFor({ state: 'detached' })
  check('a change to it is in every table', (await fills()).filter((f) => f === 'rgb(255, 242, 204)').length >= 2, await fills())
  await shot('table-changed')
  await page.keyboard.press('ControlOrMeta+z')
  check('and undone at once', !(await fills()).includes('rgb(255, 242, 204)'), await fills())
  await menu('Delete table style')
  await section.getByRole('button', { name: 'Table style: Grid Table 4 Accent 1' }).waitFor()
  check('deleted, its tables are in the one it was based on', !(await style('Menu')) && (await fills()).includes('rgb(68, 114, 196)'), await fills())
} finally {
  await done(browser, logs)
}
