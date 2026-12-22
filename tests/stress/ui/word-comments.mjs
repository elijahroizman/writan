// Large Word comment sets: load, incremental relocate on edits (unrelated paragraph, inside
// commented paragraph, split, delete/undo recovery), comment mutations, save XML fidelity,
// reload round-trip, and tab switch/close.
// node tests/stress/ui/word-comments.mjs
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
const W14 = 'http://schemas.microsoft.com/office/word/2010/wordml'
const W15 = 'http://schemas.microsoft.com/office/word/2012/wordml'
const W16CID = 'http://schemas.microsoft.com/office/word/2016/wordml/cid'
const W16CEX = 'http://schemas.microsoft.com/office/word/2018/wordml/cex'
const MC = 'http://schemas.openxmlformats.org/markup-compatibility/2006'
const REL = 'http://schemas.openxmlformats.org/package/2006/relationships'
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument'
const COMMENTS_REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments'
const COMMENTS_EX_REL = 'http://schemas.microsoft.com/office/2011/relationships/commentsExtended'
const COMMENTS_IDS_REL = 'http://schemas.microsoft.com/office/2016/09/relationships/commentsIds'
const COMMENTS_CEX_REL = 'http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible'
const DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'

const hex8 = (n) => n.toString(16).toUpperCase().padStart(8, '0')

async function buildLargeCommentDoc() {
  const threadsCount = 220
  const bodyParas = []
  const commentsXml = []
  const commentsExXml = []
  const commentsIdsXml = []
  const commentsExtXml = []

  // Paragraph 0: unrelated uncommented paragraph for typing tests.
  bodyParas.push(
    `<w:p w14:paraId="${hex8(1)}"><w:r><w:t xml:space="preserve">Introductory paragraph without any comments for editing tests.</w:t></w:r></w:p>`,
  )

  // Paragraph 1: has TWO range comments + duplicate commentRangeStart/End for id 0 (first-match check).
  const p1Id = hex8(2)
  bodyParas.push(
    `<w:p w14:paraId="${p1Id}">` +
      '<w:r><w:t xml:space="preserve">Alpha </w:t></w:r>' +
      '<w:commentRangeStart w:id="0"/><w:r><w:t xml:space="preserve">first middle target phrase</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r>' +
      '<w:r><w:t xml:space="preserve"> gap words </w:t></w:r>' +
      '<w:commentRangeStart w:id="1"/><w:r><w:t xml:space="preserve">second target phrase</w:t></w:r><w:commentRangeEnd w:id="1"/><w:r><w:commentReference w:id="1"/></w:r>' +
      '<w:r><w:t xml:space="preserve"> tail words </w:t></w:r>' +
      // Duplicate marker for id 0 later in the same paragraph; first-match semantics must pick "first middle target phrase".
      '<w:commentRangeStart w:id="0"/><w:r><w:t xml:space="preserve">duplicate ignored</w:t></w:r><w:commentRangeEnd w:id="0"/>' +
      '</w:p>',
  )

  // Paragraph 2: paragraph used for split/delete/undo tests.
  const p2Id = hex8(3)
  bodyParas.push(
    `<w:p w14:paraId="${p2Id}">` +
      '<w:r><w:t xml:space="preserve">Before split </w:t></w:r>' +
      '<w:commentRangeStart w:id="2"/><w:r><w:t xml:space="preserve">movable anchored span</w:t></w:r><w:commentRangeEnd w:id="2"/><w:r><w:commentReference w:id="2"/></w:r>' +
      '<w:r><w:t xml:space="preserve"> after split.</w:t></w:r>' +
      '</w:p>',
  )

  // Paragraph 3: point comment (commentReference only, no commentRangeStart).
  const p3Id = hex8(4)
  bodyParas.push(
    `<w:p w14:paraId="${p3Id}">` +
      '<w:r><w:t xml:space="preserve">Point comment anchor here</w:t></w:r>' +
      '<w:r><w:commentReference w:id="3"/></w:r>' +
      '<w:r><w:t xml:space="preserve"> continuing sentence.</w:t></w:r>' +
      '</w:p>',
  )

  // Paragraph 4: comment to delete for lost-anchor + undo recovery test.
  const p4Id = hex8(5)
  bodyParas.push(
    `<w:p w14:paraId="${p4Id}">` +
      '<w:r><w:t xml:space="preserve">Keep prefix </w:t></w:r>' +
      '<w:commentRangeStart w:id="4"/><w:r><w:t xml:space="preserve">vanishing phrase</w:t></w:r><w:commentRangeEnd w:id="4"/><w:r><w:commentReference w:id="4"/></w:r>' +
      '<w:r><w:t xml:space="preserve"> keep suffix.</w:t></w:r>' +
      '</w:p>',
  )

  let nextCommentId = 5
  const threadMeta = [
    { id: '0', cParaId: hex8(0x10000), durable: hex8(0x20000), resolved: false, reply: true },
    { id: '1', cParaId: hex8(0x10001), durable: hex8(0x20001), resolved: true, reply: false },
    { id: '2', cParaId: hex8(0x10002), durable: hex8(0x20002), resolved: false, reply: false },
    { id: '3', cParaId: hex8(0x10003), durable: hex8(0x20003), resolved: false, reply: false },
    { id: '4', cParaId: hex8(0x10004), durable: hex8(0x20004), resolved: false, reply: false },
  ]

  // Paragraphs 5..219: remaining threads across 215 paragraphs.
  for (let i = 5; i < threadsCount; i++) {
    const pId = hex8(i + 2)
    const cid = String(nextCommentId++)
    const cParaId = hex8(0x10000 + i)
    const durable = hex8(0x20000 + i)
    const resolved = i % 11 === 0
    const reply = i % 3 === 0
    threadMeta.push({ id: cid, cParaId, durable, resolved, reply })
    bodyParas.push(
      `<w:p w14:paraId="${pId}">` +
        `<w:r><w:t xml:space="preserve">Section ${i} lead text </w:t></w:r>` +
        `<w:commentRangeStart w:id="${cid}"/><w:r><w:t xml:space="preserve">clause${String(i).padStart(3, '0')}</w:t></w:r><w:commentRangeEnd w:id="${cid}"/><w:r><w:commentReference w:id="${cid}"/></w:r>` +
        `<w:r><w:t xml:space="preserve"> trailing notes for paragraph ${i}.</w:t></w:r>` +
        '</w:p>',
    )
  }

  let replySeq = 0
  for (const t of threadMeta) {
    commentsXml.push(
      `<w:comment w:id="${t.id}" w:author="Reviewer" w:date="2026-01-10T10:00:00Z" w:initials="RV">` +
        `<w:p w14:paraId="${t.cParaId}"><w:r><w:t>Thread note #${t.id}</w:t></w:r></w:p>` +
        '</w:comment>',
    )
    commentsExXml.push(`<w15:commentEx w15:paraId="${t.cParaId}" w15:done="${t.resolved ? '1' : '0'}"/>`)
    commentsIdsXml.push(`<w16cid:commentId w16cid:paraId="${t.cParaId}" w16cid:durableId="${t.durable}"/>`)
    commentsExtXml.push(`<w16cex:commentExtensible w16cex:durableId="${t.durable}" w16cex:dateUtc="2026-01-10T10:00:00Z"/>`)
    if (t.reply) {
      const rid = String(nextCommentId++)
      const rParaId = hex8(0x30000 + replySeq)
      const rDurable = hex8(0x40000 + replySeq)
      replySeq++
      commentsXml.push(
        `<w:comment w:id="${rid}" w:author="Editor" w:date="2026-01-10T11:00:00Z" w:initials="ED">` +
          `<w:p w14:paraId="${rParaId}"><w:r><w:t>Reply to #${t.id}</w:t></w:r></w:p>` +
          '</w:comment>',
      )
      commentsExXml.push(`<w15:commentEx w15:paraId="${rParaId}" w15:paraIdParent="${t.cParaId}" w15:done="${t.resolved ? '1' : '0'}"/>`)
      commentsIdsXml.push(`<w16cid:commentId w16cid:paraId="${rParaId}" w16cid:durableId="${rDurable}"/>`)
      commentsExtXml.push(`<w16cex:commentExtensible w16cex:durableId="${rDurable}" w16cex:dateUtc="2026-01-10T11:00:00Z"/>`)
    }
  }

  const zip = new JSZip()
  zip.file(
    '[Content_Types].xml',
    `${DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">` +
      '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
      '<Default Extension="xml" ContentType="application/xml"/>' +
      '<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>' +
      '<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>' +
      '<Override PartName="/word/commentsExtended.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtended+xml"/>' +
      '<Override PartName="/word/commentsIds.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsIds+xml"/>' +
      '<Override PartName="/word/commentsExtensible.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.commentsExtensible+xml"/>' +
      '</Types>',
  )
  zip.file('_rels/.rels', `${DECL}<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}" Target="word/document.xml"/></Relationships>`)
  zip.file(
    'word/_rels/document.xml.rels',
    `${DECL}<Relationships xmlns="${REL}">` +
      `<Relationship Id="rIdC1" Type="${COMMENTS_REL}" Target="comments.xml"/>` +
      `<Relationship Id="rIdC2" Type="${COMMENTS_EX_REL}" Target="commentsExtended.xml"/>` +
      `<Relationship Id="rIdC3" Type="${COMMENTS_IDS_REL}" Target="commentsIds.xml"/>` +
      `<Relationship Id="rIdC4" Type="${COMMENTS_CEX_REL}" Target="commentsExtensible.xml"/>` +
      '</Relationships>',
  )
  zip.file(
    'word/document.xml',
    `${DECL}<w:document xmlns:w="${W}" xmlns:w14="${W14}" xmlns:mc="${MC}" mc:Ignorable="w14"><w:body>${bodyParas.join('')}<w:sectPr/></w:body></w:document>`,
  )
  zip.file(
    'word/comments.xml',
    `${DECL}<w:comments xmlns:w="${W}" xmlns:w14="${W14}" xmlns:mc="${MC}" mc:Ignorable="w14">${commentsXml.join('')}</w:comments>`,
  )
  zip.file(
    'word/commentsExtended.xml',
    `${DECL}<w15:commentsEx xmlns:w15="${W15}" xmlns:mc="${MC}" mc:Ignorable="w15">${commentsExXml.join('')}</w15:commentsEx>`,
  )
  zip.file(
    'word/commentsIds.xml',
    `${DECL}<w16cid:commentsIds xmlns:w16cid="${W16CID}" xmlns:mc="${MC}" mc:Ignorable="w16cid">${commentsIdsXml.join('')}</w16cid:commentsIds>`,
  )
  zip.file(
    'word/commentsExtensible.xml',
    `${DECL}<w16cex:commentsExtensible xmlns:w16cex="${W16CEX}" xmlns:mc="${MC}" mc:Ignorable="w16cex">${commentsExtXml.join('')}</w16cex:commentsExtensible>`,
  )
  return {
    bytes: await zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' }),
    threadsCount,
    replyCount: replySeq,
    deletedParaId: threadMeta[0].cParaId,
    deletedDurableId: threadMeta[0].durable,
    keptParaId: threadMeta[2].cParaId,
    keptDurableId: threadMeta[2].durable,
  }
}

/** Parts can be anywhere: relationships say where, some with `../`. */
const storyPath = (name) => (name === 'endnotes' || name === 'comments' ? `notes/${name}.xml` : `word/${name}.xml`)

/** A comment with a reply in each of a footnote, an endnote, a header, a footer and a text box. */
async function buildStoriesDoc() {
  const names = ['footnote', 'endnote', 'header', 'footer', 'box']
  const marks = (n) => {
    const each = (m) => [n, n + 1].map((id) => `<w:${m} w:id="${id}"/>`).join('')
    return `${each('commentRangeStart')}<w:r><w:t>text</w:t></w:r>${each('commentRangeEnd')}<w:r><w:commentReference w:id="${n}"/><w:t>kept${n}</w:t></w:r><w:r><w:commentReference w:id="${n + 1}"/></w:r>`
  }
  const para = (body) => `<w:p>${body}</w:p>`
  const part = (root, body) => `${DECL}<w:${root} xmlns:w="${W}" xmlns:w14="${W14}">${body}</w:${root}>`
  const type = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
  const parts = [
    ['footnotes', 'footnotes', part('footnotes', `<w:footnote w:id="2">${para(marks(0))}</w:footnote>`)],
    ['endnotes', 'endnotes', part('endnotes', `<w:endnote w:id="2">${para(marks(2))}</w:endnote>`)],
    ['header1', 'header', part('hdr', para(marks(4)))],
    ['footer1', 'footer', part('ftr', para(marks(6)))],
    ['comments', 'comments', part('comments', names.flatMap((name, i) => [name, `re ${name}`].map((t, k) => `<w:comment w:id="${i * 2 + k}" w:author="Wes"><w:p w14:paraId="${hex8(0x50000 + i * 2 + k)}"><w:r><w:t>${t}</w:t></w:r></w:p></w:comment>`)).join(''))],
    ['commentsExtended', null, `${DECL}<w15:commentsEx xmlns:w15="${W15}">${names.map((_, i) => `<w15:commentEx w15:paraId="${hex8(0x50000 + i * 2)}" w15:done="0"/><w15:commentEx w15:paraId="${hex8(0x50001 + i * 2)}" w15:paraIdParent="${hex8(0x50000 + i * 2)}" w15:done="0"/>`).join('')}</w15:commentsEx>`],
  ]
  const ct = 'application/vnd.openxmlformats-officedocument.wordprocessingml'
  const zip = new JSZip()
  zip.file('[Content_Types].xml', `${DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="${ct}.document.main+xml"/>${parts.map(([name, kind]) => `<Override PartName="/${storyPath(name)}" ContentType="${ct}.${kind ?? name}+xml"/>`).join('')}</Types>`)
  zip.file('_rels/.rels', `${DECL}<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}" Target="word/document.xml"/></Relationships>`)
  zip.file('word/_rels/document.xml.rels', `${DECL}<Relationships xmlns="${REL}">${parts.map(([name, kind], i) => `<Relationship Id="r${i}" Type="${kind ? `${type}/${kind}` : COMMENTS_EX_REL}" Target="${storyPath(name).startsWith('word/') ? `${name}.xml` : `../${storyPath(name)}`}"/>`).join('')}</Relationships>`)
  for (const [name, , xml] of parts) zip.file(storyPath(name), xml)
  const box = `<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml" style="width:90pt;height:40pt"><v:textbox><w:txbxContent>${para(marks(8))}</w:txbxContent></v:textbox></v:shape></w:pict></w:r>`
  zip.file(
    'word/document.xml',
    `${DECL}<w:document xmlns:w="${W}" xmlns:r="${type}"><w:body>${para(`<w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:endnoteReference w:id="2"/></w:r>${box}`)}<w:sectPr><w:headerReference w:type="default" r:id="r2"/><w:footerReference w:type="default" r:id="r3"/></w:sectPr></w:body></w:document>`,
  )
  return { names, bytes: await zip.generateAsync({ type: 'nodebuffer' }) }
}

const source = join(TMP, 'word-comments-large.docx')
const savedCopy = join(TMP, 'word-comments-saved.docx')
const fixture = await buildLargeCommentDoc()
writeFileSync(source, fixture.bytes)

const { browser, page, logs } = await launch({
  init: () => localStorage.setItem('workspace.authorName', 'Ada'),
})
try {
  await start(page)
  await open(page, source)

  await page.waitForSelector('.docx-page-content span', { timeout: 30000 })
  await page.waitForFunction(() => !window.__docxEditor?.progressive, null, { timeout: 30000 })
  await page.waitForFunction(
    (expected) => document.querySelectorAll('.comment').length === expected,
    fixture.threadsCount,
    { timeout: 30000 },
  )

  const initial = await page.evaluate(() => {
    const cards = [...document.querySelectorAll('.comment')]
    const quotes = cards.slice(0, 5).map((c) => c.querySelector('.comment-quote')?.textContent ?? '')
    const resolved = cards.slice(0, 5).map((c) => c.classList.contains('resolved'))
    const replyCount = document.querySelectorAll('.comment-reply').length
    const marks = (window.__docxEditor.overlay.marks ?? []).filter((m) => m[5] === 'comments')
    return { count: cards.length, quotes, resolved, replyCount, markCount: marks.length }
  })
  check('all 220 comment threads loaded', initial.count === fixture.threadsCount, JSON.stringify(initial))
  check('all replies loaded under their threads', initial.replyCount === fixture.replyCount, `${initial.replyCount} vs ${fixture.replyCount}`)
  check('first-match semantics preserved for duplicate commentRangeStart/End ids', initial.quotes[0] === 'first middle target phrase', JSON.stringify(initial.quotes))
  check('second comment in same paragraph anchored accurately', initial.quotes[1] === 'second target phrase', JSON.stringify(initial.quotes))
  check('point comment without range start has empty quote', initial.quotes[3] === '', JSON.stringify(initial.quotes))
  check('resolved thread state loaded from commentsExtended.xml', initial.resolved[0] === false && initial.resolved[1] === true, JSON.stringify(initial.resolved))
  check('comment highlights painted in overlay', initial.markCount > 0, `markCount=${initial.markCount}`)

  const commentMarks = () =>
    page.evaluate(() => (window.__docxEditor.overlay.marks ?? []).filter((m) => m[5] === 'comments').map((m) => ({ page: m[0], x: m[1], y: m[2], w: m[3], id: m[6] })))

  // 1. Edit in an unrelated paragraph (paragraph 0): highlights must stay intact and no anchor becomes lost.
  const marksBeforeUnrelated = await commentMarks()
  await page.evaluate(() => {
    const e = window.__docxEditor
    e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
    e.run({ cmd: 'insertText', text: 'Prefix ' })
  })
  await page.waitForTimeout(420)
  const afterUnrelated = await page.evaluate(() => ({
    lost: document.querySelectorAll('.comment-quote.lost').length,
    firstQuote: document.querySelector('.comment .comment-quote')?.textContent,
    markCount: (window.__docxEditor.overlay.marks ?? []).filter((m) => m[5] === 'comments').length,
  }))
  check('editing an unrelated paragraph loses zero comments', afterUnrelated.lost === 0, JSON.stringify(afterUnrelated))
  check('editing an unrelated paragraph keeps comment highlights', afterUnrelated.markCount === marksBeforeUnrelated.length, `${afterUnrelated.markCount} vs ${marksBeforeUnrelated.length}`)

  // 2. Edit inside a commented paragraph (paragraph 1): before comment, inside comment, and after comment.
  const firstMarkBefore = (await commentMarks()).find((m) => m.id === '0')
  await page.evaluate(() => {
    const e = window.__docxEditor
    e.run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
    e.run({ cmd: 'insertText', text: 'WIDE PREFIX ' })
  })
  await page.waitForTimeout(420)
  const firstMarkShifted = (await commentMarks()).find((m) => m.id === '0')
  check('typing before a comment shifts its highlight right', !!firstMarkBefore && !!firstMarkShifted && firstMarkShifted.x > firstMarkBefore.x + 10, JSON.stringify({ before: firstMarkBefore, after: firstMarkShifted }))

  // Edit INSIDE the commented phrase "first middle target phrase" (between first 8 and last 8 chars).
  await page.evaluate(() => {
    const e = window.__docxEditor
    const p1 = JSON.parse(e.doc.paragraphs())[1].text
    const at = p1.indexOf('target')
    e.run({ cmd: 'select', anchor: [[1], at], focus: [[1], at] })
    e.run({ cmd: 'insertText', text: 'updated ' })
  })
  await page.waitForTimeout(420)
  const expandedQuote = await page.locator('.comment .comment-quote').first().textContent()
  check('typing inside a commented phrase updates its anchor quote', expandedQuote === 'first middle updated target phrase', JSON.stringify(expandedQuote))

  // Edit AFTER the commented phrases in paragraph 1: first mark stays in place.
  const markBeforeTailEdit = (await commentMarks()).find((m) => m.id === '0')
  await page.evaluate(() => {
    const e = window.__docxEditor
    const p1 = JSON.parse(e.doc.paragraphs())[1].text
    e.run({ cmd: 'select', anchor: [[1], p1.length], focus: [[1], p1.length] })
    e.run({ cmd: 'insertText', text: ' appended' })
  })
  await page.waitForTimeout(420)
  const markAfterTailEdit = (await commentMarks()).find((m) => m.id === '0')
  check('typing after a comment keeps its highlight position stable', !!markBeforeTailEdit && !!markAfterTailEdit && Math.abs(markAfterTailEdit.x - markBeforeTailEdit.x) < 1, JSON.stringify({ before: markBeforeTailEdit, after: markAfterTailEdit }))

  // 3. Split paragraph 2 before "movable anchored span": comment follows text into the new paragraph.
  const mark2BeforeSplit = (await commentMarks()).find((m) => m.id === '1')
  await page.evaluate(() => {
    const e = window.__docxEditor
    const p2 = JSON.parse(e.doc.paragraphs())[2].text
    const at = p2.indexOf('movable anchored span')
    e.run({ cmd: 'select', anchor: [[2], at], focus: [[2], at] })
    e.run({ cmd: 'enter' })
  })
  await page.waitForTimeout(420)
  const mark2AfterSplit = (await commentMarks()).find((m) => m.id === '1')
  const lostAfterSplit = await page.locator('.comment-quote.lost').count()
  check('splitting a commented paragraph keeps the anchor found and moves its highlight down', lostAfterSplit === 0 && !!mark2BeforeSplit && !!mark2AfterSplit && mark2AfterSplit.y > mark2BeforeSplit.y + 4, JSON.stringify({ lostAfterSplit, before: mark2BeforeSplit, after: mark2AfterSplit }))

  // 4. Delete commented text in paragraph 5 (originally paragraph 4 before split) -> becomes lost; undo -> recovers!
  await page.evaluate(() => {
    const e = window.__docxEditor
    const paras = JSON.parse(e.doc.paragraphs())
    const idx = paras.findIndex((p) => p.text.includes('vanishing phrase'))
    const at = paras[idx].text.indexOf('vanishing phrase')
    e.run({ cmd: 'select', anchor: [paras[idx].path, at], focus: [paras[idx].path, at + 'vanishing phrase'.length] })
    e.run({ cmd: 'backspace', word: false })
  })
  await page.waitForTimeout(420)
  check('deleting a commented phrase marks its anchor lost', (await page.locator('.comment-quote.lost').count()) === 1)

  // Edit an unrelated paragraph while a comment is lost (exercises incremental lost-anchor handling).
  await page.evaluate(() => {
    const e = window.__docxEditor
    e.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 0] })
    e.run({ cmd: 'insertText', text: 'More ' })
  })
  await page.waitForTimeout(420)
  check('editing an unrelated paragraph keeps the lost comment lost and all others intact', (await page.locator('.comment-quote.lost').count()) === 1)

  // Undo both edits (unrelated edit + deletion) to recover the lost anchor.
  await page.evaluate(() => {
    window.__docxEditor.run({ cmd: 'undo' })
    window.__docxEditor.run({ cmd: 'undo' })
  })
  await page.waitForTimeout(420)
  check('undoing deletion recovers the lost comment anchor', (await page.locator('.comment-quote.lost').count()) === 0)

  // 4b. Delete an entire commented paragraph (select from end of previous paragraph across paragraph 4 to end of paragraph 4),
  //     verify anchor becomes lost, then undo and verify recovery.
  await page.evaluate(() => {
    const e = window.__docxEditor
    const paras = JSON.parse(e.doc.paragraphs())
    const idx = paras.findIndex((p) => p.text.includes('vanishing phrase'))
    e.run({ cmd: 'select', anchor: [paras[idx - 1].path, paras[idx - 1].text.length], focus: [paras[idx].path, paras[idx].text.length] })
    e.run({ cmd: 'backspace', word: false })
  })
  await page.waitForTimeout(420)
  check('deleting an entire commented paragraph marks its comment lost', (await page.locator('.comment-quote.lost').count()) === 1)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  await page.waitForTimeout(420)
  check('undoing whole-paragraph deletion recovers the lost comment', (await page.locator('.comment-quote.lost').count()) === 0)

  // 5. Mutate comments: delete thread #0 (which also has a reply and commentsIds/commentsExtensible entries),
  //    add a reply to thread #2, resolve thread #2, add a new comment thread on paragraph 0 + reply to it.
  await page.locator('.comment').first().getByRole('button', { name: 'Delete thread' }).click()
  await page.waitForFunction((n) => document.querySelectorAll('.comment').length === n, fixture.threadsCount - 1)

  // Reply to thread #2 (now the 2nd card because thread #0 was deleted, #1 is resolved, #2 is 3rd card -> find by text).
  const thread2Card = page.locator('.comment', { has: page.locator('.comment-text', { hasText: /^Thread note #2$/ }) })
  await thread2Card.click()
  await thread2Card.getByPlaceholder('Reply').fill('Indexed reply on existing thread')
  await thread2Card.getByRole('button', { name: 'Reply', exact: true }).click()
  await thread2Card.locator('.comment-text', { hasText: 'Indexed reply on existing thread' }).waitFor()

  // Resolve thread #2.
  await thread2Card.getByRole('button', { name: 'Resolve' }).click()
  check('resolving marks the thread resolved', await thread2Card.evaluate((el) => el.classList.contains('resolved')))

  // Add a brand-new thread on paragraph 0, then reply to that brand-new thread too.
  await page.evaluate(() => {
    const e = window.__docxEditor
    const p0 = JSON.parse(e.doc.paragraphs())[0].text
    const word = 'Introductory'
    const at = p0.indexOf(word)
    e.run({ cmd: 'select', anchor: [[0], at], focus: [[0], at + word.length] })
  })
  await page.getByRole('button', { name: /Add comment/ }).click()
  await page.getByPlaceholder('Add a comment').fill('Brand new top thread')
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
  const newCard = page.locator('.comment', { hasText: 'Brand new top thread' })
  await newCard.waitFor()
  await newCard.getByPlaceholder('Reply').fill('Reply on brand new thread')
  await newCard.getByRole('button', { name: 'Reply', exact: true }).click()
  await newCard.locator('.comment-text', { hasText: 'Reply on brand new thread' }).waitFor()

  // 6. Save bytes and inspect OOXML parts for exact semantic fidelity.
  const savedBytes = Uint8Array.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
  const savedZip = await JSZip.loadAsync(savedBytes)
  const docXml = await savedZip.file('word/document.xml').async('string')
  const commentsPart = await savedZip.file('word/comments.xml').async('string')
  const commentsExPart = await savedZip.file('word/commentsExtended.xml').async('string')
  const commentsIdsPart = await savedZip.file('word/commentsIds.xml').async('string')
  const commentsExtPart = await savedZip.file('word/commentsExtensible.xml').async('string')

  check('deleted thread #0 markers were removed from document.xml', !docXml.includes('w:id="0"'))
  check('deleted thread #0 removed from comments.xml', !commentsPart.includes('w:id="0"'))
  check('deleted thread #0 paraId removed from commentsIds.xml', !commentsIdsPart.includes(fixture.deletedParaId))
  check('deleted thread #0 durableId removed from commentsExtensible.xml', !commentsExtPart.includes(fixture.deletedDurableId))
  check('kept thread #2 paraId and durableId preserved in commentsIds/Extensible', commentsIdsPart.includes(fixture.keptParaId) && commentsExtPart.includes(fixture.keptDurableId))
  check('new thread and both new replies written to comments.xml', commentsPart.includes('Brand new top thread') && commentsPart.includes('Reply on brand new thread') && commentsPart.includes('Indexed reply on existing thread'))
  check('resolved thread #2 marked done="1" in commentsExtended.xml', new RegExp(`paraId="${fixture.keptParaId}"[^>]*done="1"`).test(commentsExPart))

  // 7. Reload saved copy in a second tab, switch tabs, and close the first tab cleanly.
  writeFileSync(savedCopy, Buffer.from(savedBytes))
  const firstTabId = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  await open(page, savedCopy)
  await page.waitForFunction(
    (expected) => document.querySelectorAll('.view[data-active="true"] .comment').length === expected,
    fixture.threadsCount,
    { timeout: 30000 },
  )
  const reloaded = await page.evaluate(() => {
    const view = document.querySelector('.view[data-active="true"]')
    const texts = [...view.querySelectorAll('.comment-text')].map((el) => el.textContent)
    const thread2 = [...view.querySelectorAll('.comment')].find((el) => [...el.querySelectorAll('.comment-text')].some((t) => t.textContent === 'Thread note #2'))
    return {
      hasNew: texts.includes('Brand new top thread'),
      hasNewReply: texts.includes('Reply on brand new thread'),
      hasExistingReply: texts.includes('Indexed reply on existing thread'),
      deletedGone: !texts.includes('Thread note #0'),
      thread2Resolved: !!thread2?.classList.contains('resolved'),
    }
  })
  check('reloaded document preserves all new, replied, resolved, and deleted comment changes', reloaded.hasNew && reloaded.hasNewReply && reloaded.hasExistingReply && reloaded.deletedGone && reloaded.thread2Resolved, JSON.stringify(reloaded))

  // Switch back to first tab, then back to reloaded tab, then close first tab cleanly.
  await page.evaluate(async (firstId) => {
    const ws = window.__workspace.useWorkspace
    const secondId = ws.getState().activeId
    ws.getState().activate(firstId)
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    ws.getState().activate(secondId)
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    ws.setState({ tabs: ws.getState().tabs.map((t) => (t.id === firstId ? { ...t, dirty: false } : t)) })
    await ws.getState().closeTab(firstId)
  }, firstTabId)
  const remainingTabs = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)
  check('tab switch and close succeeded cleanly', remainingTabs === 1, `tabs=${remainingTabs}`)

  // 8. Comments in notes, headers, footers and text boxes: deleting one takes its markers out of the part it's in.
  const stories = await buildStoriesDoc()
  const storiesPath = join(TMP, 'word-comments-stories.docx')
  writeFileSync(storiesPath, stories.bytes)
  await open(page, storiesPath)
  const view = page.locator('.view[data-active="true"]')
  await page.waitForFunction((n) => document.querySelectorAll('.view[data-active="true"] .comment').length === n, stories.names.length)
  const cardOf = (name) => view.locator('.comment').filter({ has: page.locator('.comment-text').getByText(name, { exact: true }) })
  for (const name of stories.names) {
    await cardOf(name).locator('.comment-text').first().click()
    await cardOf(name).getByRole('button', { name: 'Delete reply' }).click()
  }
  const storyParts = async () => {
    const zip = await JSZip.loadAsync(Uint8Array.from(await page.evaluate(async () => [...(await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes())])))
    return Promise.all(['footnotes', 'endnotes', 'header1', 'footer1', 'document'].map((p) => zip.file(storyPath(p)).async('string')))
  }
  const countOf = (xml, id) => ['commentRangeStart', 'commentRangeEnd', 'commentReference'].map((m) => xml.split(`<w:${m} w:id="${id}"`).length - 1).join()
  const replyless = await storyParts()
  stories.names.forEach((name, i) => {
    const xml = replyless[i]
    check(`a deleted reply in a ${name} leaves no marker, and its comment keeps its own`, countOf(xml, i * 2 + 1) === '0,0,0' && countOf(xml, i * 2) === '1,1,1', `${countOf(xml, i * 2 + 1)} ${countOf(xml, i * 2)}`)
  })
  for (const name of stories.names) await cardOf(name).getByRole('button', { name: 'Delete thread' }).click()
  const empty = await storyParts()
  check('nor does a deleted comment, and the text in its run stays', stories.names.every((_, i) => countOf(empty[i], i * 2) === '0,0,0' && empty[i].includes(`kept${i * 2}`)), JSON.stringify(empty.map((x, i) => countOf(x, i * 2))))
} catch (err) {
  check('word-comments test finished without exception', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
