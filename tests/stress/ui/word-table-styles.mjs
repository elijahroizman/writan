// Table styles in Word documents: Word's own from the inspector, the parts of a table that have looks,
// and a style of the file's own. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const section = page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^Table( options)?$/ }) })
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

  // A style someone else made: it shows in its colors, can be picked, and stays in the file.
  const zip = await JSZip.loadAsync(await saved())
  const styles = await zip.file('word/styles.xml').async('string')
  const own = '<w:style w:type="table" w:customStyle="1" w:styleId="Menu"><w:name w:val="Menu"/><w:basedOn w:val="TableGrid"/><w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="1F3864"/></w:tcPr></w:tblStylePr></w:style>'
  zip.file('word/styles.xml', styles.replace('</w:styles>', `${own}</w:styles>`))
  const path = join(TMP, 'table-styles.docx')
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  await page.evaluate(() => void (window.__before = window.__docxEditor))
  await open(page, [path])
  await page.waitForFunction(() => window.__docxEditor && window.__docxEditor !== window.__before && window.__docxEditor.state.page.total)
  await page.locator('.docx-page:visible').first().waitFor()
  await page.locator('.docx-page-content:visible span', { hasText: 'Noodles' }).first().click()
  await section.getByRole('button', { name: 'Table style: Grid Table 4 Accent 1' }).click()
  await looks.getByRole('button', { name: 'Menu', exact: true }).click()
  await section.getByRole('button', { name: 'Table style: Menu' }).waitFor()
  check('a file’s own style goes on the table', (await fills()).includes('rgb(31, 56, 100)'), await fills())
  check('and stays in the file', (await style('Menu')).includes('w:fill="1F3864"') && (await part('document')).includes('<w:tblStyle w:val="Menu"/>'), await style('Menu'))
  await shot('table-changed')
  await page.keyboard.press('ControlOrMeta+z')
  await section.getByRole('button', { name: 'Table style: Grid Table 4 Accent 1' }).waitFor()
  check('and undone at once', (await fills()).includes('rgb(68, 114, 196)'), await fills())
} finally {
  await done(browser, logs)
}
