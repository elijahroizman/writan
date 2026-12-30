// Citing sources in a Word document and listing them in a bibliography, from the inspector's dialogs, in the saved file
// and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : JSON.stringify(detail))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
page.setDefaultTimeout(8000)
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
// (A citation is one thing in the text, so what it says comes from beside it, as for agents.)
await page.addInitScript(() => {
  window.__says = () =>
    JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => {
      const said = p.text.includes('￼') ? JSON.parse(window.__docxEditor.doc.altTexts(new Uint32Array(p.path))) : []
      let k = 0
      return [...p.text].map((c, i) => (c !== '￼' ? c : p.marks?.includes(i) ? '' : said[k++].join(''))).join('')
    })
})
const texts = () => page.evaluate(() => window.__says())
const says = (text) => page.waitForFunction((t) => window.__says().includes(t), text, { timeout: 10000 })
const select = async (text, word) => {
  const [path, from] = await page.evaluate(
    ([t, w]) => {
      const p = JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.text.startsWith(t))
      return [p.path, w ? p.text.indexOf(w) : p.text.length]
    },
    [text, word],
  )
  await run({ cmd: 'select', anchor: [path, from], focus: [path, from + (word?.length ?? 0)] })
}
const bytes = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const xml = async () => (await JSZip.loadAsync(await bytes())).file('word/document.xml').async('string')
const act = (name) => page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^References$/ }) }).getByRole('button', { name, exact: true }).click()
const dialog = page.locator('.style-dialog')
const field = (name) => dialog.locator('label.field', { has: page.locator('.field-label', { hasText: new RegExp(`^${name}$`) }) }).locator('select, input')
const press = async (name) => {
  await dialog.getByRole('button', { name, exact: true }).click()
  await dialog.waitFor({ state: 'detached' })
}
const cites = () => page.evaluate(() => window.__docxEditor.references().cites)
const fill = async (fields) => {
  for (const [name, value] of Object.entries(fields)) await field(name).fill(value)
}

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Pizza is old ')
  await page.keyboard.press('Enter')
  await page.keyboard.type('Dough rises slowly ')
  await page.keyboard.press('Enter')

  // With no sources yet, a citation starts with a new one.
  await select('Pizza')
  await page.getByRole('button', { name: 'References', exact: true }).click()
  await act('Citation')
  await dialog.waitFor()
  await field('Author').fill('Baker, Anna Lee; Mary Jones')
  await fill({ Title: 'The Art of Pizza', Year: '2010', City: 'Naples', Publisher: 'Forno Press' })
  await shot('source')
  await press('Cite')
  await says('Pizza is old (Baker & Jones, 2010)')
  const saved = await xml()
  check('it’s Word’s own citation', saved.includes('<w:sdtPr><w:citation/></w:sdtPr>') && saved.includes(' CITATION Bak10 \\l 1033 '), saved.slice(0, 3000))
  await page.keyboard.press('ControlOrMeta+z')
  check('one step takes it back, with its source', (await texts())[0] === 'Pizza is old ' && !(await cites()).sources.length, await texts())
  await page.keyboard.press('ControlOrMeta+Shift+z')
  await says('Pizza is old (Baker & Jones, 2010)')

  // A second source, of another kind, cited along with the first.
  await select('Dough')
  await act('Citation')
  await dialog.waitFor()
  await dialog.getByRole('button', { name: 'New source', exact: true }).click()
  await field('Kind').selectOption({ label: 'Website' })
  await dialog.getByRole('checkbox', { name: 'The author is an organization' }).click()
  await field('Author').fill('World Pizza Association')
  await fill({ Title: 'Dough', Website: 'Pizza School', URL: 'https://example.com/dough', Year: '2021' })
  await press('Cite')
  await says('Dough rises slowly (World Pizza Association, 2021)')
  const end = async (text) => {
    const [path, len] = await page.evaluate((t) => {
      const p = JSON.parse(window.__docxEditor.doc.paragraphs()).find((p) => p.text.startsWith(t))
      return [p.path, p.text.length]
    }, text)
    await run({ cmd: 'select', anchor: [path, len], focus: [path, len] })
  }
  await end('Dough')
  await act('Citation')
  await dialog.waitFor()
  check('the citation at the caret opens as it is', (await dialog.locator('.list-item.active').innerText()).startsWith('World Pizza'), await dialog.innerHTML())
  await field('Pages').fill('5-7')
  await shot('citation')
  await press('Save')
  await says('Dough rises slowly (World Pizza Association, 2021, pp. 5-7)')

  // The bibliography, and another style for all of it.
  await run({ cmd: 'select', anchor: [[2], 0], focus: [[2], 0] })
  await act('Bibliography')
  await dialog.waitFor()
  await field('Title').selectOption({ label: 'References' })
  await shot('bibliography-dialog')
  await press('Insert')
  const listed = await xml()
  check('it lists the sources, as Word’s own does', listed.includes('<w:docPartGallery w:val="Bibliographies"/>') && listed.includes('<w:bibliography/>') && listed.includes('Naples: Forno Press.'), listed.slice(-3000))
  await shot('document')
  await end('Pizza')
  await act('Citation')
  await dialog.waitFor()
  await field('Style').selectOption('IEEE')
  await press('Save')
  await says('Pizza is old [1]')
  await says('Dough rises slowly [2, pp. 5-7]')
  await shot('numbered')

  // Changing a source changes what's made from it.
  await end('Pizza')
  await act('Citation')
  await dialog.waitFor()
  await dialog.getByRole('button', { name: 'Edit source', exact: true }).click()
  check('its names are as they were typed', (await field('Author').inputValue()) === 'Baker, Anna Lee; Jones, Mary', await field('Author').inputValue())
  await field('Year').fill('2012')
  await dialog.getByRole('button', { name: 'Save', exact: true }).click()
  await dialog.getByRole('button', { name: 'New source', exact: true }).waitFor()
  check('a source that’s cited can’t be deleted', await dialog.getByRole('button', { name: 'Delete source' }).isDisabled(), '')
  await press('Cancel')
  check('the bibliography follows', (await xml()).includes('Forno Press, 2012.'), '')

  const file = join(TMP, 'citations.docx')
  writeFileSync(file, await bytes())
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length && JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text.startsWith('Pizza is old')))
  await page.evaluate(() => window.__docxEditor.loadCommands())
  const again = await cites()
  check('it’s all there once it’s opened again', again.style === 'IEEE' && again.sources.length === 2 && again.sources.every((s) => s.cited), again)
  await end('Pizza')
  await page.getByRole('button', { name: 'References', exact: true }).click()
  await act('Citation')
  await dialog.waitFor()
  await press('Remove')
  await says('Dough rises slowly [1, pp. 5-7]')
  check('and one taken out numbers the rest again', (await texts())[0] === 'Pizza is old ', await texts())
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
