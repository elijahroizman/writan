// An index made in Word: it's brought up to date from the entries marked in the text, saved as Word has it, and can be
// taken out. SHOTS=dir saves screenshots.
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
const texts = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => p.text.replace(/￼/g, '')))
const says = (text) => page.waitForFunction((t) => JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text.replace(/￼/g, '') === t), text, { timeout: 10000 })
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

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  for (const line of ['A harbor shelters boats.', 'Every harbor has a pilot.', 'The index']) {
    await page.keyboard.type(line)
    await page.keyboard.press('Enter')
  }

  // An index someone made in Word, with its entries marked.
  const zip = await JSZip.loadAsync(await bytes())
  const mark = (kind) => `<w:r><w:fldChar w:fldCharType="${kind}"/></w:r>`
  const instr = (code) => `<w:r><w:instrText xml:space="preserve"> ${code} </w:instrText></w:r>`
  const xe = (code) => `${mark('begin')}${instr(`XE ${code}`)}${mark('end')}`
  const index = `<w:p>${mark('begin')}${instr('INDEX \\h "A" \\c "1"')}${mark('separate')}<w:r><w:t>old</w:t></w:r>${mark('end')}</w:p>`
  let body = await zip.file('word/document.xml').async('string')
  const after = (text, more) => {
    const at = body.indexOf('</w:p>', body.indexOf(text))
    body = body.slice(0, at) + more + body.slice(at)
  }
  after('A harbor', xe('"harbor"') + xe('"boats:at high tide" \\b'))
  after('Every harbor', xe('"pilot" \\t "See harbor"'))
  after('The index', `</w:p>${index.slice(0, -'</w:p>'.length)}`)
  zip.file('word/document.xml', body)
  const file = join(TMP, 'index.docx')
  writeFileSync(file, await zip.generateAsync({ type: 'nodebuffer' }))
  await page.evaluate(() => void (window.__before = window.__docxEditor))
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor && window.__docxEditor !== window.__before && window.__docxEditor.sizes.length)
  await says('old')
  check('the marks don’t show in the text', (await texts())[0] === 'A harbor shelters boats.', await texts())
  const tools = page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^References$/ }) })
  await page.getByRole('button', { name: 'References', exact: true }).click()
  await tools.getByRole('button', { name: 'Update fields', exact: true }).click()
  await page.getByText('Updated 1 index.').waitFor()
  await page.keyboard.press('Enter')
  await says('harbor, 1')
  const made = (await texts()).slice(3).filter(Boolean)
  check('updating it lists what’s marked', made.join('|') === 'B|boats|at high tide, 1|H|harbor, 1|P|pilot. See harbor', made)
  const saved = await xml()
  check('it’s still Word’s own field, and the marks stay', saved.includes('INDEX \\h "A" \\c "1"') && saved.includes(' XE "boats:at high tide" \\b '), saved.slice(0, 3000))
  await shot('index')
  await select('harbor, 1')

  // The right-click menu takes it out.
  const spot = await page.evaluate(() => {
    const e = window.__docxEditor
    const [p, x, y, h] = e.overlay.caret
    return e.toClient(p, x - 4, y + h / 2)
  })
  await page.mouse.click(spot.x, spot.y, { button: 'right' })
  await page.getByRole('menuitem', { name: 'Remove index' }).click()
  await page.waitForFunction(() => !JSON.parse(window.__docxEditor.doc.paragraphs()).some((p) => p.text === 'harbor, 1'))
  check('it can be taken out, and the entries stay', ((await xml()).match(/ XE /g) ?? []).length === 3, await texts())
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
