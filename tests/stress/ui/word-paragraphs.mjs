// Tab stops, borders, shading and what keeps paragraphs together in Word documents, through the
// inspector's panels: set, changed and taken off, in the saved file and once it's opened again.
// SHOTS=dir saves screenshots.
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
const section = page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: /^Paragraph$/ }) })
const button = (name) => section.getByRole('button', { name, exact: true })

async function savedBytes() {
  return Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
}
/** A saved paragraph's properties. */
async function ppr(n) {
  const doc = await (await JSZip.loadAsync(await savedBytes())).file('word/document.xml').async('string')
  const p = [...doc.matchAll(/<w:p[ >].*?<\/w:p>/gs)][n][0]
  return /<w:pPr>.*?<\/w:pPr>/s.exec(p)?.[0] ?? ''
}
/** Where a word is on the page. */
const left = (word) => page.evaluate((w) => [...document.querySelectorAll('.docx-page-content span')].find((s) => s.textContent.trim() === w && s.getClientRects().length)?.getBoundingClientRect().left, word)

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Soup\t12.50\nNoodles\t9.00\nClosed on Mondays.')

  // Tab stops.
  await select(0, 1)
  const before = await left('12.50')
  await button('Tab stops').click()
  await section.getByRole('button', { name: 'Add tab stop' }).click()
  await section.getByLabel('Position in inches').fill('4')
  await section.getByLabel('Position in inches').press('Enter')
  await section.getByLabel('Alignment').last().selectOption('decimal')
  await section.getByLabel('Leader').selectOption('dot')
  check('the file has the stop on both paragraphs', (await ppr(0)).includes('<w:tabs><w:tab w:val="decimal" w:leader="dot" w:pos="5760"/></w:tabs>') && (await ppr(1)).includes('w:pos="5760"'), await ppr(0))
  const after = await left('12.50')
  check('the text goes to it', after > before + 100, `${before} ${after}`)
  await shot('tabs')
  await section.getByRole('button', { name: 'Add tab stop' }).click()
  check('another goes half an inch on', (await ppr(0)).includes('w:pos="6480"'), await ppr(0))
  const first = section.getByLabel('Position in inches').first()
  await first.focus()
  for (let i = 0; i < 3; i++) await first.press('ArrowUp')
  await first.press('Enter')
  check('the arrow keys move one past another', (await ppr(0)).includes('w:pos="6480"') && (await ppr(0)).includes('w:pos="6840"') && !(await ppr(0)).includes('w:pos="5760"'), await ppr(0))
  await page.keyboard.press('ControlOrMeta+z')
  await section.getByRole('button', { name: 'Remove tab stop' }).last().click()
  check('and can be removed', !(await ppr(0)).includes('w:pos="6480"'), await ppr(0))

  // Borders and shading.
  await select(2)
  await button('Borders and shading').click()
  await button('Box').click()
  await section.locator('label.field', { has: page.locator('.field-label', { hasText: /^Line$/ }) }).locator('select').selectOption('double')
  await section.getByRole('button', { name: 'Border color: Blue' }).click()
  await section.getByRole('button', { name: 'Shading: Light yellow' }).click()
  let xml = await ppr(2)
  check('a box in the line and color picked', ['top', 'left', 'bottom', 'right'].every((s) => new RegExp(`<w:${s} w:val="double" w:sz="4" w:space="\\d" w:color="2F5496"/>`).test(xml)), xml)
  const across = () => page.evaluate(() => [...document.querySelectorAll('.docx-page-content .ln-h')].map((l) => [l.getBoundingClientRect().top, parseFloat(getComputedStyle(l).borderTopWidth)]))
  const lines = await across()
  check('a double line is drawn as two', lines.length === 4 && lines.every(([, w]) => w >= 1) && lines[1][0] - lines[0][0] >= 2, lines)
  const above = await page.evaluate(() => document.querySelector('.docx-page-content .ln-h').getBoundingClientRect().top)
  await section.getByLabel('Top', { exact: true }).fill('12')
  await section.getByLabel('Top', { exact: true }).press('Enter')
  check('a side goes as far from the text as asked', /<w:top [^>]*w:space="12"/.test(await ppr(2)) && /<w:bottom [^>]*w:space="1"/.test(await ppr(2)) && (await across())[2][0] > lines[2][0] + 10, `${above} ${await ppr(2)}`)
  await page.keyboard.press('ControlOrMeta+z')
  check('and the shading', xml.includes('<w:shd w:val="clear" w:color="auto" w:fill="FFF2CC"/>'), xml)
  await shot('borders')
  const pick = (label) => section.locator('label.field', { has: page.locator('.field-label', { hasText: new RegExp(`^${label}$`) }) }).locator('select')
  await pick('Side').selectOption('bottom')
  await pick('Line').selectOption('dashDotStroked')
  check('one side can have a line of its own', /<w:top w:val="double"/.test(await ppr(2)) && /<w:bottom w:val="dashDotStroked" w:sz="24"/.test(await ppr(2)), await ppr(2))
  await shot('striped')
  await page.keyboard.press('ControlOrMeta+z')
  await button('Left border').click()
  xml = await ppr(2)
  check('one side comes off alone', !xml.includes('<w:left') && xml.includes('<w:right'), xml)

  // Keeping together.
  await button('Keep together').click()
  await section.getByLabel('Keep with next').check()
  check('kept with the next', (await ppr(2)).startsWith('<w:pPr><w:keepNext/>'), await ppr(2))
  await shot('keep')
  await page.keyboard.press('ControlOrMeta+z')
  check('undo takes it back', !(await ppr(2)).includes('keepNext') && !(await section.getByLabel('Keep with next').isChecked()), await ppr(2))

  // Opened again.
  const path = join(TMP, 'paragraphs.docx')
  writeFileSync(path, await savedBytes())
  await open(page, [path])
  await page.waitForFunction(() => window.__docxEditor && !window.__docxEditor.state.canUndo && window.__docxEditor.state.page.total)
  await page.locator('.docx-page:visible').first().waitFor()
  await select(2)
  await button('Borders and shading').click()
  check('a reopened file shows them', (await button('Top border').getAttribute('aria-pressed')) === 'true' && (await button('Left border').getAttribute('aria-pressed')) === 'false')
  await button('No borders').click()
  await button('No shading').click()
  xml = await ppr(2)
  check('and all of it comes off', !xml.includes('pBdr') && !xml.includes('w:shd'), xml)
} finally {
  await done(browser, logs)
}
