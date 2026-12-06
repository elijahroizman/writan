// Track changes in the Word editor: the marks on the page, going to a change, hiding the marks,
// turning tracking on, recording typing and deleting, saving them as Word does, reopening, undo.
// node tests/stress/ui/track-changes-recording.mjs
import { writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, shot, TMP } from './harness.mjs'

const file = resolve(import.meta.dirname, '../samples/tracked-contract.docx')
const saved = join(TMP, 'track-changes-recorded.docx')
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1200 } })
// The name tracked changes are made under, as the comments' name box would have kept it.
await page.addInitScript(() => localStorage.setItem('workspace.authorName', 'Ada'))
await start(page)
await open(page, file)

const undoKey = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'
const section = page.locator('.section:visible', { has: page.getByRole('switch', { name: 'Track changes' }) })
const items = () => page.locator('.revision:visible').allTextContents()
const spans = (text) => page.locator('.docx-page-content:visible span', { hasText: text })
const style = (text, prop) => spans(text).first().evaluate((el, p) => getComputedStyle(el)[p], prop)
const parts = async () => {
  const bytes = await page.evaluate(async () => {
    const s = window.__workspace.useWorkspace.getState()
    return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
  })
  const zip = await JSZip.loadAsync(Uint8Array.from(bytes))
  return { bytes, document: await zip.file('word/document.xml').async('string'), settings: (await zip.file('word/settings.xml')?.async('string')) ?? '' }
}
const editor = (f, arg) => page.evaluate(f, arg)

await page.locator('.docx-page').first().waitFor()
await section.waitFor()
await page.waitForTimeout(500)

// ── The marks on the page
check('deleted text is struck through', (await style(/^30$/, 'textDecorationLine')).includes('line-through'))
check('inserted text is underlined', (await style(/^14$/, 'textDecorationLine')).includes('underline'))
const bob = await style(/^14$/, 'color')
const ann = await style(/^in full $/, 'color')
check('each author has a color of their own', bob !== ann && bob === (await style(/^30$/, 'color')), `${bob} ${ann}`)
check('a change bar marks each changed line', (await page.locator('.docx-page-content .ln-v').count()) === 4, String(await page.locator('.docx-page-content .ln-v').count()))
// The deleted "30" and inserted "14" sit side by side, as Word shows them: no gap between.
const gap = await page.evaluate(() => {
  const [a, b] = ['30', '14'].map((t) => [...document.querySelectorAll('.docx-page-content span')].find((s) => s.textContent === t).getBoundingClientRect())
  return b.left - a.right
})
check('a deletion and the insertion after it touch', Math.abs(gap) < 1.5, gap.toFixed(2))

// ── The inspector
check('the section counts the changes', (await section.locator('.block-count').textContent()) === '6')
const dots = await page.locator('.revision-dot').evaluateAll((els) => [...new Set(els.map((e) => getComputedStyle(e).backgroundColor))])
check('the list shows each author in their color', dots.length === 2 && dots.includes(bob) && dots.includes(ann), JSON.stringify(dots))
await shot(page, join(TMP, 'track-changes-page.png'), '.docx-page')
await shot(page, join(TMP, 'track-changes-inspector.png'), section)

await page.locator('.revision-go').nth(2).click()
const selected = await editor(() => window.__docxEditor.state.hasSelection)
check('clicking a change selects its text on the page', selected)

// ── No markup
await page.getByRole('switch', { name: 'Show markup' }).click()
await page.waitForTimeout(200)
check('without markup, deleted text is hidden', (await spans(/^30$/).count()) === 0)
check('without markup, inserted text looks like the rest', !(await style('Disputes', 'textDecorationLine')).includes('underline'))
check('without markup, there are no change bars', (await page.locator('.docx-page-content .ln-v').count()) === 0)
await page.getByRole('switch', { name: 'Show markup' }).click()
await page.waitForTimeout(200)
check('markup comes back', (await spans(/^30$/).count()) === 1)

// ── Recording
check('tracking starts off for this file', !(await editor(() => window.__docxEditor.state.tracking)))
await page.getByRole('switch', { name: 'Track changes' }).click()
check('the switch turns tracking on', await editor(() => window.__docxEditor.state.tracking))
check('turning it on is an unsaved change', await editor(() => window.__docxEditor.state.dirty))

// Type at the end of clause 3 ("… written notice."), before its full stop.
await editor(() => {
  const e = window.__docxEditor
  const text = '3. Either party may end this agreement with 30 days’ written notice'
  e.run({ cmd: 'select', anchor: [[3], text.length], focus: [[3], text.length] })
  e.focus()
})
await page.keyboard.type(' by email')
// And delete the word "final" in clause 1.
await editor(() => {
  const e = window.__docxEditor
  const at = '1. The Supplier will deliver the '.length
  e.run({ cmd: 'select', anchor: [[1], at], focus: [[1], at + 'final '.length] })
  e.focus()
})
await page.keyboard.press('Backspace')
await page.waitForTimeout(200)
const list = (await items()).join('|')
check('typing shows as Ada’s insertion', list.includes('InsertedAda by email'), list)
check('deleting shows as Ada’s deletion', list.includes('DeletedAdafinal '), list)
check('the deleted word stays on the page, struck through', (await style(/^final $/, 'textDecorationLine')).includes('line-through'))
check('the typed text is underlined', (await style(/^ by email$/, 'textDecorationLine')).includes('underline'))

// Backspacing your own insertion removes it rather than marking it.
await editor(() => {
  const e = window.__docxEditor
  const text = '3. Either party may end this agreement with 30 days’ written notice by email'
  e.run({ cmd: 'select', anchor: [[3], text.length], focus: [[3], text.length] })
  e.focus()
})
await page.keyboard.press('Backspace')
await page.waitForTimeout(100)
check('backspacing your own insertion takes the letter away', (await items()).join('|').includes('InsertedAda by emai|'), (await items()).join('|'))
await page.keyboard.type('l')

// ── Saving as Word does, and reopening
let { bytes, document: xml, settings } = await parts()
check('the insertion is saved as w:ins with the author', /<w:ins w:id="\d+" w:author="Ada" w:date="\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ"><w:r><w:t xml:space="preserve"> by email<\/w:t><\/w:r><\/w:ins>/.test(xml), xml.slice(0, 600))
check('the deletion is saved as w:del with w:delText', /<w:del w:id="\d+" w:author="Ada" w:date="[^"]+"><w:r><w:delText xml:space="preserve">final <\/w:delText><\/w:r><\/w:del>/.test(xml))
check('the original changes are still there', xml.includes('w:author="Bob Lee"') && xml.includes('w:author="Ann Patel"') && xml.includes('rPrChange'))
check('the setting is saved', settings.includes('<w:trackRevisions/>'), settings)
writeFileSync(saved, Buffer.from(bytes))
await open(page, saved)
await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2)
await page.locator('.docx-page:visible').first().waitFor()
await page.waitForTimeout(800)
check('the saved file reopens with tracking on', await editor(() => window.__docxEditor.state.tracking))
const reopened = (await items()).join('|')
check('the reopened file lists all eight changes', (await items()).length === 8 && reopened.includes('InsertedAda by email') && reopened.includes('DeletedAdafinal '), reopened)

// ── Undo, then accepting a recorded change
await editor(() => window.__docxEditor.focus())
await page.getByRole('button', { name: 'Reject deleted change' }).nth(0).click()
check('rejecting Bob’s deletion leaves seven', (await items()).length === 7)
await page.keyboard.press(undoKey)
check('undo brings it back', (await items()).length === 8)
const accept = page.locator('.revision', { hasText: 'by email' }).getByRole('button', { name: 'Accept inserted change' })
await accept.click()
check('accepting Ada’s insertion leaves the text without its mark', (await items()).length === 7 && (await spans(' by email').count()) >= 1 && !(await style(' by email', 'textDecorationLine')).includes('underline'))

await done(browser, logs)
