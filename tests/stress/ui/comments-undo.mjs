// Comments can be added and removed as ordinary undoable edits, and survive save/reopen.
// node tests/stress/ui/comments-undo.mjs
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, tabs, check, done, TMP } from './harness.mjs'

const source = join(TMP, 'comments-undo-source.docx')
const savedCopy = join(TMP, 'comments-undo-saved.docx')
const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
const R = 'http://schemas.openxmlformats.org/package/2006/relationships'
const zip = new JSZip()
zip.file('[Content_Types].xml', '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
zip.file('_rels/.rels', `<Relationships xmlns="${R}"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`)
zip.file('word/_rels/document.xml.rels', `<Relationships xmlns="${R}"/>`)
zip.file('word/document.xml', `<w:document xmlns:w="${W}" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body><w:p><w:r><w:t>A commentable sentence.</w:t></w:r></w:p><w:sectPr/></w:body></w:document>`)
writeFileSync(source, await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' }))

const { browser, page, logs } = await launch()
await start(page)
await open(page, source)
const undoKey = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'
const redoKey = process.platform === 'darwin' ? 'Meta+Shift+z' : 'Control+y'
const commentText = page.locator('.comment-text', { hasText: 'Needs a sharper verb' })
const bytes = async () => Uint8Array.from(await page.evaluate(async () => {
  const s = window.__workspace.useWorkspace.getState()
  return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
}))
const parts = async () => {
  const z = await JSZip.loadAsync(await bytes())
  return { document: await z.file('word/document.xml').async('string'), comments: await z.file('word/comments.xml')?.async('string') }
}

await page.locator('.docx-stage').click()
await page.keyboard.press(process.platform === 'darwin' ? 'Meta+a' : 'Control+a')
await page.getByRole('button', { name: /Add comment/ }).click()
await page.getByPlaceholder('Your name').fill('Ada')
await page.getByPlaceholder('Add a comment').fill('Needs a sharper verb')
await page.getByRole('button', { name: 'Comment', exact: true }).click()
await commentText.waitFor()
check('posting a comment shows it', await commentText.isVisible())
check('posting a comment marks the document unsaved', (await tabs(page)).some((t) => t.dirty))
check('the comment is in the saved package', (await parts()).comments?.includes('Needs a sharper verb') === true)

await page.keyboard.press(undoKey)
await page.locator('.comment-text', { hasText: 'Needs a sharper verb' }).waitFor({ state: 'detached' })
check('undo removes the new comment', (await page.locator('.comment-text').count()) === 0)
check('undo back to the opened state clears the unsaved mark', (await tabs(page)).every((t) => !t.dirty), JSON.stringify(await tabs(page)))

await page.keyboard.press(redoKey)
await commentText.waitFor()
check('redo restores the comment', await commentText.isVisible())
await page.getByRole('button', { name: 'Delete thread' }).click()
check('deleting removes the comment', (await page.locator('.comment-text').count()) === 0)
await page.evaluate(() => window.__docxEditor.focus())
await page.keyboard.press(undoKey)
await commentText.waitFor()
check('undo restores a deleted comment', await commentText.isVisible())

writeFileSync(savedCopy, Buffer.from(await bytes()))
await open(page, savedCopy)
const visibleComment = page.locator('.comment-text:visible', { hasText: 'Needs a sharper verb' })
await visibleComment.waitFor()
check('a file written by Writan reopens with the comment', await visibleComment.isVisible())
check('the reopened file has Word comment markup', (await parts()).document.includes('commentRangeStart'))
await page.screenshot({ path: join(TMP, 'comments-undo.png') })

await done(browser, logs)
