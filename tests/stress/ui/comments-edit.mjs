// Word comments and replies can be edited in place (#10): an undoable edit, saved into the
// comment that was already in the file, which keeps its author, date, style and thread.
// node tests/stress/ui/comments-edit.mjs
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, tabs, check, done, TMP } from './harness.mjs'

const source = join(TMP, 'comments-edit-source.docx')
const savedCopy = join(TMP, 'comments-edit-saved.docx')
const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
const W14 = 'http://schemas.microsoft.com/office/word/2010/wordml'
const W15 = 'http://schemas.microsoft.com/office/word/2012/wordml'
const R = 'http://schemas.openxmlformats.org/package/2006/relationships'
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const comment = (id, author, paraId, text) =>
  `<w:comment w:id="${id}" w:author="${author}" w:date="2025-03-04T05:06:07Z" w:initials="X"><w:p w14:paraId="${paraId}"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:annotationRef/></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>${text}</w:t></w:r></w:p></w:comment>`
const raw = (id, author, paraId, runs) =>
  `<w:comment w:id="${id}" w:author="${author}" w:date="2025-03-04T05:06:07Z" w:initials="X"><w:p w14:paraId="${paraId}"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr>${runs}</w:p></w:comment>`
// Word's mark and the words in one run.
const shared = raw(2, 'Ada Lovelace', '1A000003', '<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:annotationRef/><w:t>Shared remark</w:t></w:r>')
// Bold in the middle and a line break: editing as plain text would lose them.
const rich = raw(3, 'Ada Lovelace', '1A000004', '<w:r><w:annotationRef/></w:r><w:r><w:t xml:space="preserve">Rich </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r><w:r><w:br/><w:t>remark</w:t></w:r>')
// Two paragraphs in different styles: saving them as one line would lose the second style.
const styles =
  '<w:comment w:id="4" w:author="Ada Lovelace" w:date="2025-03-04T05:06:07Z" w:initials="X"><w:p w14:paraId="1A000005"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:annotationRef/></w:r><w:r><w:t>Styled first</w:t></w:r></w:p><w:p w14:paraId="1A000006"><w:pPr><w:pStyle w:val="Normal"/></w:pPr><w:r><w:t>Styled second</w:t></w:r></w:p></w:comment>'
// Tracked formatting: copying the run would repeat the change's id.
const tracked = raw(5, 'Ada Lovelace', '1A000007', '<w:r><w:annotationRef/></w:r><w:r><w:rPr><w:b/><w:rPrChange w:id="90" w:author="Ada Lovelace" w:date="2025-03-04T05:06:07Z"><w:rPr/></w:rPrChange></w:rPr><w:t>Tracked look</w:t></w:r>')
// Only a spelling language and no proofing set on the second run: saving gives the words one run's
// properties, so the language would be lost.
const proofed = raw(6, 'Ada Lovelace', '1A000008', '<w:r><w:annotationRef/></w:r><w:r><w:t xml:space="preserve">Proofed </w:t></w:r><w:r><w:rPr><w:lang w:val="en-GB"/><w:noProof/></w:rPr><w:t>words</w:t></w:r>')
// Saving writes back everything but the words exactly only for plain runs of words after Word's
// mark, so each of these is locked and saved as it was.
const locks = [
  ['Tabbed paragraph', 'a tab', '<w:r><w:annotationRef/></w:r><w:r><w:t>Tab</w:t><w:tab/><w:t>stop</w:t></w:r>'],
  ['Indented paragraph', 'a tab in front', '<w:r><w:annotationRef/></w:r><w:r><w:tab/><w:t>Indented</w:t></w:r>'],
  ['Spaced paragraph', 'spaces in front', '<w:r><w:annotationRef/></w:r><w:r><w:t xml:space="preserve">  Spaced</w:t></w:r>'],
  ['Trailing paragraph', 'spaces at the end', '<w:r><w:annotationRef/></w:r><w:r><w:t xml:space="preserve">Trailing  </w:t></w:r>'],
  ['Marked paragraph', 'words before Word’s mark', '<w:r><w:t>Words</w:t><w:annotationRef/><w:t xml:space="preserve"> around the mark</w:t></w:r>'],
  ['Hyphen paragraph', 'a non-breaking hyphen', '<w:r><w:annotationRef/></w:r><w:r><w:t>well</w:t><w:noBreakHyphen/><w:t>formed</w:t></w:r>'],
  ['Soft paragraph', 'a soft hyphen', '<w:r><w:annotationRef/></w:r><w:r><w:t>hy</w:t><w:softHyphen/><w:t>phen</w:t></w:r>'],
  ['Symbol paragraph', 'a symbol', '<w:r><w:annotationRef/></w:r><w:r><w:t>Tick</w:t><w:sym w:font="Wingdings" w:char="F0FC"/></w:r>'],
  ['Return paragraph', 'a carriage return', '<w:r><w:annotationRef/></w:r><w:r><w:t>Line</w:t><w:cr/><w:t>return</w:t></w:r>'],
].map(([anchor, what, runs], i) => ({ id: 7 + i, anchor, what, xml: raw(7 + i, 'Ada Lovelace', `1B0000${String(i).padStart(2, '0')}`, runs) }))
// A thread whose second reply answers the first, and the first is marked done. Editing the thread's
// first comment must leave both entries in commentsExtended.xml as they were.
const answerEntries = ['<w15:commentEx w15:paraId="1C000002" w15:paraIdParent="1C000001" w15:done="1"/>', '<w15:commentEx w15:paraId="1C000003" w15:paraIdParent="1C000002" w15:done="0"/>']
// Two paragraphs that look the same, each with its own ids. Saved as one line, the last paragraph
// stays, with its own ids.
const twoParagraphs = `<w:comment w:id="19" w:author="Ada Lovelace" w:date="2025-03-04T05:06:07Z" w:initials="X">${['first', 'second']
  .map((w, i) => `<w:p w14:paraId="1C00000${4 + i}" w14:textId="2C00000${4 + i}"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr>${i ? '' : '<w:r><w:annotationRef/></w:r>'}<w:r><w:t>Merge ${w}</w:t></w:r></w:p>`)
  .join('')}</w:comment>`
// Spelling marks in the first line: editing only the second line leaves the first as it was.
const keptLine = '<w:p w14:paraId="1C000007" w14:textId="2C000007"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:annotationRef/></w:r><w:r><w:t xml:space="preserve">Keep </w:t></w:r><w:proofErr w:type="spellStart"/><w:r><w:t>speling</w:t></w:r><w:proofErr w:type="spellEnd"/></w:p>'
const proofErrs = `<w:comment w:id="21" w:author="Ada Lovelace" w:date="2025-03-04T05:06:07Z" w:initials="X">${keptLine}<w:p w14:paraId="1C000008" w14:textId="2C000008"><w:pPr><w:pStyle w:val="CommentText"/></w:pPr><w:r><w:t>Change me</w:t></w:r></w:p></w:comment>`
// Paragraph marks set to different spelling settings: deleting a line would give the other line its settings.
const marks =
  '<w:comment w:id="22" w:author="Ada Lovelace" w:date="2025-03-04T05:06:07Z" w:initials="X"><w:p w14:paraId="1C000009"><w:pPr><w:pStyle w:val="CommentText"/><w:rPr><w:lang w:val="en-GB"/></w:rPr></w:pPr><w:r><w:annotationRef/></w:r><w:r><w:t>British line</w:t></w:r></w:p><w:p w14:paraId="1C00000A"><w:pPr><w:pStyle w:val="CommentText"/><w:rPr><w:noProof/></w:rPr></w:pPr><w:r><w:t>Unchecked line</w:t></w:r></w:p></w:comment>'
const extras = [
  { ids: [16, 17, 18], anchor: 'Threaded paragraph' },
  { ids: [19], anchor: 'Merged paragraph' },
  { ids: [20], anchor: 'Feed paragraph' },
  { ids: [21], anchor: 'Proofing paragraph' },
  { ids: [22], anchor: 'Mark paragraph' },
]
const zip = new JSZip()
zip.file(
  '[Content_Types].xml',
  '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/><Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/></Types>',
)
zip.file('_rels/.rels', `<Relationships xmlns="${R}"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="word/document.xml"/></Relationships>`)
zip.file(
  'word/_rels/document.xml.rels',
  `<Relationships xmlns="${R}"><Relationship Id="rId1" Type="${REL}/comments" Target="comments.xml"/><Relationship Id="rId2" Type="http://schemas.microsoft.com/office/2011/relationships/commentsExtended" Target="commentsExtended.xml"/></Relationships>`,
)
zip.file(
  'word/document.xml',
  `<w:document xmlns:w="${W}" xmlns:w14="${W14}"><w:body><w:p w14:paraId="0A000001"><w:r><w:t xml:space="preserve">Before </w:t></w:r><w:commentRangeStart w:id="0"/><w:commentRangeStart w:id="1"/><w:r><w:t>the commented words</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r><w:r><w:t xml:space="preserve"> after.</w:t></w:r></w:p><w:p w14:paraId="0A000002"><w:commentRangeStart w:id="2"/><w:r><w:t>Second paragraph</w:t></w:r><w:commentRangeEnd w:id="2"/><w:r><w:commentReference w:id="2"/></w:r></w:p><w:p w14:paraId="0A000003"><w:commentRangeStart w:id="3"/><w:r><w:t>Third paragraph</w:t></w:r><w:commentRangeEnd w:id="3"/><w:r><w:commentReference w:id="3"/></w:r></w:p>${[4, 5, 6].map((n) => `<w:p w14:paraId="0A00000${n}"><w:commentRangeStart w:id="${n}"/><w:r><w:t>${['Fourth', 'Fifth', 'Sixth'][n - 4]} paragraph</w:t></w:r><w:commentRangeEnd w:id="${n}"/><w:r><w:commentReference w:id="${n}"/></w:r></w:p>`).join('')}${locks.map((l, i) => `<w:p w14:paraId="0B0000${String(i).padStart(2, '0')}"><w:commentRangeStart w:id="${l.id}"/><w:r><w:t>${l.anchor}</w:t></w:r><w:commentRangeEnd w:id="${l.id}"/><w:r><w:commentReference w:id="${l.id}"/></w:r></w:p>`).join('')}${extras.map((x, i) => `<w:p w14:paraId="0C0000${String(i).padStart(2, '0')}">${x.ids.map((id) => `<w:commentRangeStart w:id="${id}"/>`).join('')}<w:r><w:t>${x.anchor}</w:t></w:r>${x.ids.map((id) => `<w:commentRangeEnd w:id="${id}"/><w:r><w:commentReference w:id="${id}"/></w:r>`).join('')}</w:p>`).join('')}<w:sectPr/></w:body></w:document>`,
)
zip.file('word/comments.xml', `<w:comments xmlns:w="${W}" xmlns:w14="${W14}">${comment(0, 'Grace Hopper', '1A000001', 'Original remark')}${comment(1, 'Alan Turing', '1A000002', 'Original reply')}${shared}${rich}${styles}${tracked}${proofed}${locks.map((l) => l.xml).join('')}${comment(16, 'Grace Hopper', '1C000001', 'Threaded root')}${comment(17, 'Alan Turing', '1C000002', 'First answer')}${comment(18, 'Ada Lovelace', '1C000003', 'Second answer')}${twoParagraphs}${comment(20, 'Grace Hopper', '1C000006', 'Feed remark')}${proofErrs}${marks}</w:comments>`)
zip.file('word/commentsExtended.xml', `<w15:commentsEx xmlns:w15="${W15}"><w15:commentEx w15:paraId="1A000001" w15:done="0"/><w15:commentEx w15:paraId="1A000002" w15:paraIdParent="1A000001" w15:done="0"/><w15:commentEx w15:paraId="1A000003" w15:done="0"/><w15:commentEx w15:paraId="1A000004" w15:done="0"/><w15:commentEx w15:paraId="1A000006" w15:done="0"/><w15:commentEx w15:paraId="1A000007" w15:done="0"/><w15:commentEx w15:paraId="1A000008" w15:done="0"/>${locks.map((_, i) => `<w15:commentEx w15:paraId="1B0000${String(i).padStart(2, '0')}" w15:done="0"/>`).join('')}<w15:commentEx w15:paraId="1C000001" w15:done="0"/>${answerEntries.join('')}<w15:commentEx w15:paraId="1C000005" w15:done="0"/><w15:commentEx w15:paraId="1C000006" w15:done="0"/><w15:commentEx w15:paraId="1C000008" w15:done="0"/><w15:commentEx w15:paraId="1C00000A" w15:done="0"/></w15:commentsEx>`)
mkdirSync(TMP, { recursive: true })
writeFileSync(source, await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' }))

const { browser, page, logs } = await launch({
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 3, kinds: {} } })),
})
await start(page)
await open(page, source)
const undoKey = process.platform === 'darwin' ? 'Meta+z' : 'Control+z'
const redoKey = process.platform === 'darwin' ? 'Meta+Shift+z' : 'Control+y'
const submitKey = process.platform === 'darwin' ? 'Meta+Enter' : 'Control+Enter'
const card = page.locator('.comment').first()
const text = (t) => page.locator('.comment-text', { hasText: t })
const box = page.getByRole('textbox', { name: 'Edit comment' })
const dirty = async () => (await tabs(page)).some((t) => t.dirty)
const bytes = async () =>
  Uint8Array.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const parts = async (data) => {
  const z = await JSZip.loadAsync(data ?? (await bytes()))
  return { document: await z.file('word/document.xml').async('string'), comments: await z.file('word/comments.xml').async('string'), ex: await z.file('word/commentsExtended.xml').async('string') }
}
const commentXml = (xml, id) => xml.match(new RegExp(`<w:comment [^>]*w:id="${id}"[\\s\\S]*?</w:comment>`))?.[0] ?? ''
const toDoc = () => page.evaluate(() => window.__docxEditor.focus())

try {
  await text('Original remark').waitFor()
  check('setup: the file’s comment and reply show', (await text('Original reply').count()) === 1)

  // The thread's first comment.
  await card.click()
  await card.getByRole('button', { name: 'Edit comment' }).click()
  check('Edit opens a box with the comment’s words', (await box.inputValue()) === 'Original remark')
  await box.fill('Edited remark')
  await page.keyboard.press(submitKey)
  await text('Edited remark').waitFor()
  check('⌘↩ saves the new words in place', (await text('Original remark').count()) === 0 && (await box.count()) === 0)
  check('editing a comment marks the document unsaved', await dirty())

  await toDoc()
  await page.keyboard.press(undoKey)
  await text('Original remark').waitFor()
  check('undo puts the old words back', (await text('Edited remark').count()) === 0)
  check('undo back to the opened state clears the unsaved mark', !(await dirty()), JSON.stringify(await tabs(page)))
  await page.keyboard.press(redoKey)
  await text('Edited remark').waitFor()
  check('redo puts the new words back', (await text('Original remark').count()) === 0 && (await dirty()))

  // Escape leaves it as it was.
  await card.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('Thrown away')
  await box.press('Escape')
  check('Escape cancels an edit', (await box.count()) === 0 && (await text('Edited remark').count()) === 1 && (await text('Thrown away').count()) === 0)
  // Opening and closing an edit box keeps a reply that hasn't been sent.
  const replyBox = card.getByPlaceholder('Reply')
  await replyBox.fill('Unsent reply')
  await card.getByRole('button', { name: 'Edit comment' }).click()
  await box.waitFor()
  check('the reply box hides while a comment is edited', !(await replyBox.isVisible()))
  await box.press('Escape')
  check('canceling an edit keeps the unsent reply', (await replyBox.inputValue()) === 'Unsent reply', await replyBox.inputValue())
  await replyBox.fill('')
  // Emptied words can't be saved: deleting is its own button.
  await card.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('   ')
  check('an empty comment can’t be saved', await card.getByRole('button', { name: 'Save', exact: true }).isDisabled())
  await box.press('Escape')

  // A reply, with two lines.
  await card.click()
  await card.getByRole('button', { name: 'Edit reply' }).click()
  check('Edit opens a box with the reply’s words', (await box.inputValue()) === 'Original reply')
  await box.fill('Edited reply\nSecond line')
  await card.getByRole('button', { name: 'Save', exact: true }).click()
  await text('Edited reply').waitFor()
  check('a reply is edited in place', (await text('Original reply').count()) === 0)
  await toDoc()
  await page.keyboard.press(undoKey)
  await text('Original reply').waitFor()
  check('undo puts the reply’s words back and leaves the comment edited', (await text('Edited remark').count()) === 1)
  await page.keyboard.press(redoKey)
  await text('Edited reply').waitFor()

  // A comment whose mark and words share one run.
  const sharedCard = page.locator('.comment', { hasText: 'Second paragraph' })
  await sharedCard.click()
  await sharedCard.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('Edited shared')
  await page.keyboard.press(submitKey)
  await text('Edited shared').waitFor()

  // A rich comment can't be edited, and says why.
  const richCard = page.locator('.comment', { hasText: 'Third paragraph' })
  await richCard.click()
  const richEdit = richCard.getByRole('button', { name: 'Edit comment' })
  check('a comment with mixed formatting or a line break can’t be edited', await richEdit.isDisabled())
  check('its edit button says why', /mixed formatting/.test((await richEdit.getAttribute('title')) ?? ''), await richEdit.getAttribute('title'))

  for (const [anchor, what] of [
    ['Fourth paragraph', 'paragraphs in different styles'],
    ['Fifth paragraph', 'tracked formatting'],
  ]) {
    const c = page.locator('.comment', { hasText: anchor })
    await c.click()
    check(`a comment with ${what} can’t be edited`, await c.getByRole('button', { name: 'Edit comment' }).isDisabled())
  }
  for (const l of locks) {
    const c = page.locator('.comment', { hasText: l.anchor })
    await c.click()
    check(`a comment with ${l.what} can’t be edited`, await c.getByRole('button', { name: 'Edit comment' }).isDisabled())
  }
  const shown = async (anchor) => (await page.locator('.comment', { hasText: anchor }).locator('.comment-text').first().textContent()) ?? ''
  check('a non-breaking hyphen shows as one', (await shown('Hyphen paragraph')) === 'well\u2011formed', await shown('Hyphen paragraph'))
  check('a soft hyphen shows as one', (await shown('Soft paragraph')) === 'hy\u00ADphen', await shown('Soft paragraph'))
  // Spelling settings on one run only: the words can't all keep them.
  const proofedCard = page.locator('.comment', { hasText: 'Sixth paragraph' })
  await proofedCard.click()
  check('a comment whose runs set different spelling languages can’t be edited', await proofedCard.getByRole('button', { name: 'Edit comment' }).isDisabled())

  // Only the thread's first comment changes; its replies keep their parents and done marks.
  const threadedCard = page.locator('.comment', { hasText: 'Threaded paragraph' })
  await threadedCard.click()
  await threadedCard.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('Threaded edit')
  await page.keyboard.press(submitKey)
  await text('Threaded edit').waitFor()
  // Two paragraphs saved as one line.
  const mergedCard = page.locator('.comment', { hasText: 'Merged paragraph' })
  await mergedCard.click()
  await mergedCard.getByRole('button', { name: 'Edit comment' }).click()
  check('a comment of two paragraphs opens as two lines', (await box.inputValue()) === 'Merge first\nMerge second', await box.inputValue())
  await box.fill('Merged line')
  await page.keyboard.press(submitKey)
  await text('Merged line').waitFor()
  // Pasted control characters, in an edit and in a new reply.
  const feedCard = page.locator('.comment', { hasText: 'Feed paragraph' })
  await feedCard.click()
  await feedCard.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('Page\fbreak\u0001here')
  await page.keyboard.press(submitKey)
  await text('Page').waitFor()
  check('a form feed becomes a new line and other control characters go', (await feedCard.locator('.comment-text').first().textContent()) === 'Page\nbreakhere', JSON.stringify(await feedCard.locator('.comment-text').first().textContent()))
  await feedCard.getByPlaceholder('Your name').fill('Ada')
  await feedCard.getByPlaceholder('Reply').fill('Bell\u0007reply\fend')
  await feedCard.getByRole('button', { name: 'Reply', exact: true }).click()
  await feedCard.locator('.comment-reply').waitFor()
  // Only the second line of a comment whose first line has spelling marks.
  const proofingCard = page.locator('.comment', { hasText: 'Proofing paragraph' })
  await proofingCard.click()
  await proofingCard.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('Keep speling\nChanged line')
  await page.keyboard.press(submitKey)
  await text('Changed line').waitFor()
  const markCard = page.locator('.comment', { hasText: 'Mark paragraph' })
  await markCard.click()
  check('a comment whose paragraph marks set different spelling settings can’t be edited', await markCard.getByRole('button', { name: 'Edit comment' }).isDisabled())

  // Leaving a thread closes its edit box.
  await card.click()
  await card.getByRole('button', { name: 'Edit comment' }).click()
  await box.waitFor()
  await sharedCard.click()
  await card.click()
  check('an edit box closes when its thread stops being active', (await box.count()) === 0)

  // Saved into the comments that were already in the file.
  const saved = await bytes()
  const { document, comments, ex } = await parts(saved)
  const first = commentXml(comments, 0)
  const reply = commentXml(comments, 1)
  check('the saved comment has its new words, not the old', first.includes('Edited remark') && !comments.includes('Original remark'), first)
  check('the saved reply has its new words, one paragraph per line', !comments.includes('Original reply') && (reply.match(/<w:p[ >]/g) ?? []).length === 2 && reply.includes('Second line'), reply)
  check('edited comments keep their author and date', /w:author="Grace Hopper"/.test(first) && /w:date="2025-03-04T05:06:07Z"/.test(first) && /w:author="Alan Turing"/.test(reply))
  check('edited comments keep their style and Word’s comment mark', /CommentText/.test(first) && /<w:annotationRef\/>/.test(first) && /CommentReference/.test(first) && /<w:i\/>/.test(first))
  check('the last paragraph keeps the id its thread is known by', /w14:paraId="1A000001"/.test(first) && /w14:paraId="1A000002"/.test(reply.slice(reply.lastIndexOf('<w:p '))))
  check('the reply still answers the comment', /w15:paraId="1A000002"[^>]*w15:paraIdParent="1A000001"|w15:paraIdParent="1A000001"[^>]*w15:paraId="1A000002"/.test(ex), ex)
  check('there are still exactly the file’s comments, and one new reply', (comments.match(/<w:comment /g) ?? []).length === 7 + locks.length + 8)
  const sharedXml = commentXml(comments, 2)
  check(
    'a mark sharing its run with the words keeps only the mark, so the old words don’t come back',
    sharedXml.includes('Edited shared') && !comments.includes('Shared remark') && (sharedXml.match(/<w:annotationRef\/>/g) ?? []).length === 1 && /CommentReference/.test(sharedXml),
    sharedXml,
  )
  check('a rich comment is saved as it was', commentXml(comments, 3) === rich, commentXml(comments, 3))
  check('a comment with paragraphs in different styles is saved as it was', commentXml(comments, 4) === styles, commentXml(comments, 4))
  check('a comment with tracked formatting is saved as it was', commentXml(comments, 5) === tracked, commentXml(comments, 5))
  for (const l of locks) check(`a comment with ${l.what} is saved as it was`, commentXml(comments, l.id) === l.xml, commentXml(comments, l.id))
  check('a comment whose runs set different spelling languages is saved as it was', commentXml(comments, 6) === proofed, commentXml(comments, 6))
  check('editing a thread’s first comment leaves its replies’ parents and done marks as they were', answerEntries.every((e) => ex.includes(e)), ex)
  check('editing a thread’s first comment leaves its replies’ words as they were', commentXml(comments, 17) === comment(17, 'Alan Turing', '1C000002', 'First answer') && commentXml(comments, 18) === comment(18, 'Ada Lovelace', '1C000003', 'Second answer'))
  const merged = commentXml(comments, 19)
  check(
    'two paragraphs saved as one keep the last paragraph with its own ids',
    (merged.match(/<w:p[ >]/g) ?? []).length === 1 && /<w:p w14:paraId="1C000005" w14:textId="2C000005">/.test(merged) && !merged.includes('1C000004') && merged.includes('Merged line'),
    merged,
  )
  check('no control character XML forbids is saved', !/[\0-\x08\x0B\x0C\x0E-\x1F]/.test(comments), JSON.stringify(commentXml(comments, 20)))
  const feed = commentXml(comments, 20)
  check('a form feed is saved as a new paragraph', (feed.match(/<w:p[ >]/g) ?? []).length === 2 && feed.includes('>Page<') && feed.includes('>breakhere<'), feed)
  const proofing = commentXml(comments, 21)
  check('editing one line leaves an untouched line exactly as it was, spelling marks and all', proofing.includes(keptLine) && proofing.includes('Changed line') && !proofing.includes('Change me'), proofing)
  check('a comment whose paragraph marks set different spelling settings is saved as it was', commentXml(comments, 22) === marks, commentXml(comments, 22))
  check('the document’s markers are not doubled', (document.match(/<w:commentRangeStart w:id="0"\/>/g) ?? []).length === 1 && (document.match(/<w:commentReference w:id="1"\/>/g) ?? []).length === 1)

  writeFileSync(savedCopy, Buffer.from(saved))
  await open(page, savedCopy)
  const visible = (t) => page.locator('.comment-text:visible', { hasText: t })
  await visible('Edited remark').waitFor()
  check('the saved file reopens with the edited comment and reply', (await visible('Edited reply').count()) === 1 && (await page.locator('.comment:visible').count()) === 6 + locks.length + extras.length)
  check('the reopened file keeps every reply, the new one too', (await visible('Second answer').count()) === 1 && (await visible('Bellreply').count()) === 1)
  await page.screenshot({ path: join(TMP, 'comments-edit.png') })

  // Editing again after a save, then saving again, doesn't pile up text.
  const again = page.locator('.comment:visible').first()
  await again.click()
  await again.getByRole('button', { name: 'Edit comment' }).click()
  await box.fill('Edited twice')
  await page.keyboard.press(submitKey)
  await visible('Edited twice').waitFor()
  const again2 = await parts()
  const twice = commentXml(again2.comments, 0)
  check('a second edit replaces the first', twice.includes('Edited twice') && !twice.includes('Edited remark') && (twice.match(/<w:p[ >]/g) ?? []).length === 1, twice)
  check('an edit that changes no threading leaves commentsExtended.xml as it was', again2.ex === ex, again2.ex)
} finally {
  await done(browser, logs)
}
