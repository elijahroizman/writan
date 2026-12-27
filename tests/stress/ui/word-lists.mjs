// Multilevel lists in Word documents: Word's own from the inspector's menu, and one's own levels in the
// dialog, in the saved file and once it's opened again. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, TMP, check as report, done, launch, open } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : detail)
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const select = (from, to = from) => run({ cmd: 'select', anchor: [[from], 0], focus: [[to], 1] })
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const menu = async (item) => {
  await page.getByRole('button', { name: 'Multilevel list' }).click()
  await page.getByRole('menuitem', { name: item }).waitFor()
  await shot('list-menu')
  await page.getByRole('menuitem', { name: item }).click()
}
const dialog = page.getByRole('dialog')
/** What the page shows before each paragraph's text. */
const lines = () =>
  page.evaluate(() => {
    const rows = new Map()
    for (const s of document.querySelectorAll('.docx-page:not([hidden]) .docx-page-content span')) {
      const box = s.getBoundingClientRect()
      if (!box.width || !s.textContent.trim() || s.children.length) continue
      const y = Math.round(box.bottom / 6)
      const key = [y, y - 1, y + 1].find((k) => rows.has(k)) ?? y
      rows.set(key, [...(rows.get(key) ?? []), [box.left, s.textContent.trim()]])
    }
    return [...rows].sort((a, b) => a[0] - b[0]).map(([, r]) => r.sort((a, b) => a[0] - b[0]).map((x) => x[1]).join(' '))
  })
const saved = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const part = async (name) => (await JSZip.loadAsync(await saved())).file(`word/${name}.xml`).async('string')

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Payment\nLate payment\nDelivery\nPlain text')
  await select(0, 2)
  await menu('1. 1.1. 1.1.1.')
  await select(1)
  await page.getByRole('button', { name: 'Increase indent' }).click()
  let now = await lines()
  check('the menu numbers a list by its levels', now[0] === '1. Payment' && now[1] === '1.1. Late payment' && now[2] === '2. Delivery' && now[3] === 'Plain text', now)

  // One's own.
  await menu('Edit list…')
  await dialog.waitFor()
  check('the dialog opens at the paragraph’s level', (await dialog.getByRole('button', { name: 'Level 2: 1.1.' }).getAttribute('aria-pressed')) === 'true')
  await dialog.getByLabel('Number').first().selectOption('lowerLetter')
  await dialog.getByLabel('Include the levels above').uncheck()
  await dialog.getByLabel('Before', { exact: true }).fill('(')
  await dialog.getByLabel('After', { exact: true }).fill(')')
  await dialog.getByLabel('Start at').fill('3')
  await dialog.getByLabel('Start at').press('Tab')
  check('its picture follows', await dialog.getByRole('button', { name: 'Level 2: (c)' }).isVisible())
  await shot('list-dialog')
  await dialog.getByRole('button', { name: 'Save' }).click()
  now = await lines()
  check('the list has them', now[0] === '1. Payment' && now[1] === '(c) Late payment', now)
  const numbering = await part('numbering')
  check('and the file', numbering.includes('<w:start w:val="3"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="(%2)"/>'), numbering.slice(0, 1500))
  await page.keyboard.press('ControlOrMeta+z')
  now = await lines()
  check('undo takes it back at once', now[1] === '1.1. Late payment', now)
  await page.keyboard.press('ControlOrMeta+Shift+z')

  // Opened again, and off again.
  const path = join(TMP, 'lists.docx')
  writeFileSync(path, await saved())
  await open(page, [path])
  await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.state.canUndo && window.__docxEditor.state.page.total)
  await page.locator('.docx-page:visible').first().waitFor()
  await select(1)
  await menu('Edit list…')
  await dialog.waitFor()
  check('a reopened file has the levels', await dialog.getByRole('button', { name: 'Level 2: (c)' }).isVisible())
  await dialog.getByRole('button', { name: 'Cancel' }).click()

  // A list of one level, as older Words write them: what's typed on another goes around its number.
  const zip = await JSZip.loadAsync(await saved())
  const one = (await zip.file('word/numbering.xml').async('string')).replace(/(<w:abstractNum [^>]*>).*?(<w:lvl w:ilvl="0".*?<\/w:lvl>).*?<\/w:abstractNum>/s, '$1<w:multiLevelType w:val="singleLevel"/>$2</w:abstractNum>')
  zip.file('word/numbering.xml', one)
  const single = join(TMP, 'single.docx')
  writeFileSync(single, await zip.generateAsync({ type: 'nodebuffer' }))
  await page.evaluate(() => void (window.__before = window.__docxEditor))
  await open(page, [single])
  await page.waitForFunction(() => window.__docxEditor && window.__docxEditor !== window.__before && window.__docxEditor.state.page.total)
  await page.locator('.docx-page:visible').first().waitFor()
  await select(0)
  await menu('Edit list…')
  await dialog.getByRole('button', { name: /^Level 2/ }).click()
  await dialog.getByLabel('Before', { exact: true }).pressSequentially('No. ')
  check('text on a level without a label goes around its number', await dialog.getByRole('button', { name: 'Level 2: No. 1' }).isVisible(), await dialog.getByRole('button', { name: /^Level 2/ }).getAttribute('aria-label'))
  await dialog.getByRole('button', { name: 'Save' }).click()
  check('and is saved so', /<w:lvl w:ilvl="1".*?<w:lvlText w:val="No\. %2"\/>/s.test(await part('numbering')), await part('numbering'))

  // Headings.
  await select(3)
  await menu(/Heading 1/)
  check('headings are numbered by their styles', (await part('styles')).match(/<w:numPr>(<w:ilvl w:val="\d"\/>)?<w:numId/g)?.length >= 6 && (await page.evaluate(() => window.__docxEditor.state.style)) === 'Heading1')
  await shot('list-headings')
} finally {
  await done(browser, logs)
}
