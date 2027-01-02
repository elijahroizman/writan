// What a screen reader gets of a Word document: the accessibility tree, and the text and caret in the field that has
// the keyboard, as the caret moves, text is typed and deleted, and input methods and screen readers change the field.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, ENGINE, TMP, check, done, launch, open, settled } from './harness.mjs'

const run = (text, props = '') => `<w:r><w:rPr>${props}</w:rPr><w:t xml:space="preserve">${text}</w:t></w:r>`
const p = (content, props = '') => `<w:p><w:pPr>${props}</w:pPr>${content}</w:p>`
const item = (text, list, level = 0) => p(run(text), `<w:numPr><w:ilvl w:val="${level}"/><w:numId w:val="${list}"/></w:numPr>`)
const cell = (text) => `<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>${p(run(text))}</w:tc>`
const picture = '<w:r><w:drawing><wp:inline><wp:extent cx="952500" cy="952500"/><wp:docPr id="1" name="Picture 1" descr="A blue square"/></wp:inline></w:drawing></w:r>'
const level = (i, format, text) => `<w:lvl w:ilvl="${i}"><w:start w:val="1"/><w:numFmt w:val="${format}"/><w:lvlText w:val="${text}"/></w:lvl>`

async function makeDocx(name, body) {
  const W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"'
  const type = 'application/vnd.openxmlformats-officedocument.wordprocessingml'
  const rel = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
  const zip = new JSZip()
  zip.file('[Content_Types].xml', `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="${type}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="${type}.styles+xml"/><Override PartName="/word/numbering.xml" ContentType="${type}.numbering+xml"/></Types>`)
  zip.file('_rels/.rels', `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${rel}/officeDocument" Target="word/document.xml"/></Relationships>`)
  zip.file('word/_rels/document.xml.rels', `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${rel}/styles" Target="styles.xml"/><Relationship Id="rId2" Type="${rel}/numbering" Target="numbering.xml"/></Relationships>`)
  zip.file('word/styles.xml', `<w:styles ${W}>${[1, 2].map((n) => `<w:style w:type="paragraph" w:styleId="Heading${n}"><w:name w:val="heading ${n}"/><w:pPr><w:outlineLvl w:val="${n - 1}"/></w:pPr></w:style>`).join('')}</w:styles>`)
  zip.file('word/numbering.xml', `<w:numbering ${W}><w:abstractNum w:abstractNumId="0">${level(0, 'bullet', '•')}${level(1, 'bullet', '◦')}</w:abstractNum><w:abstractNum w:abstractNumId="1">${level(0, 'decimal', '%1.')}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>`)
  zip.file('word/document.xml', `<w:document ${W}><w:body>${body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>`)
  const path = join(TMP, name)
  writeFileSync(path, await zip.generateAsync({ type: 'nodebuffer' }))
  return path
}

const LONG_LINE = 'The quick brown fox jumps over the lazy dog and then keeps running along the river bank until it gets dark, when it turns around and walks slowly home again.'
const everything = await makeDocx(
  'screen-reader.docx',
  [
    p(run('Annual report'), '<w:pStyle w:val="Heading1"/>'),
    p(run(LONG_LINE)),
    p(run('Findings'), '<w:pStyle w:val="Heading2"/>'),
    item('First bullet', 1),
    item('Nested bullet', 1, 1),
    item('Step one', 2),
    p(`${run('See the ')}<w:hyperlink w:anchor="x">${run('project site')}</w:hyperlink>${run(' for more.')}`),
    `<w:tbl><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid><w:tr>${cell('Name')}${cell('Amount')}</w:tr><w:tr>${cell('Rent')}${cell('1200')}</w:tr></w:tbl>`,
    p(run('Before ') + picture + run(' after.')),
    p(run('Last paragraph.')),
  ].join(''),
)
const long = await makeDocx('screen-reader-long.docx', Array.from({ length: 1500 }, (_, i) => p(run(`Paragraph ${i}. ${LONG_LINE}`))).join(''))

const PLAIN = ENGINE === 'webkit' && process.platform === 'linux'
const { browser, context, page, logs } = await launch()
await page.goto(BASE)
await page.waitForFunction(() => window.__workspace)

const show = async (path) => {
  const before = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  await open(page, path)
  await page.waitForFunction((id) => window.__workspace.useWorkspace.getState().activeId !== id && window.__docxEditor && !window.__docxEditor.partial && document.querySelector('.view[data-active=true] .docx-page-content span'), before)
  await page.evaluate(() => window.__docxEditor.focus())
  await page.keyboard.press('Control+Home')
}
const field = page.locator('.view[data-active=true] .wp-input')
/** The line the field's caret is in, the letter after it, what's selected, and what the line is in. */
const at = () =>
  page.evaluate(() => {
    const selection = getSelection()
    const node = selection.focusNode
    const el = node instanceof Element ? node : node.parentElement
    const line = el.closest('.wp-line') ?? node.previousSibling?.closest?.('.wp-line')
    return {
      line: line?.textContent ?? '',
      next: node.nodeType === 3 ? node.data.slice(selection.focusOffset, selection.focusOffset + 1) : '',
      selected: selection.toString(),
      tag: el.closest('h1, h2, h3, li, td, p')?.tagName,
      cell: el.closest('tr') && [el.closest('tr').ariaRowIndex ?? el.closest('tr').getAttribute('aria-rowindex'), el.closest('td').getAttribute('aria-colindex')].join(),
    }
  })
const press = async (...keys) => {
  for (const key of keys) await page.keyboard.press(key)
  return at()
}
const said = (got, want) => [Object.entries(want).every(([k, v]) => got[k] === v), JSON.stringify(got)]
/** The text of every paragraph in the document. */
const text = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).map((p) => p.text))

try {
  await show(everything)
  const tree = await page.locator('.view[data-active=true] .docx-content-mount').ariaSnapshot()
  for (const [what, line] of [
    ['a heading with its level', 'heading "Annual report" [level=1]'],
    ['a second level', 'heading "Findings" [level=2]'],
    ['a list item with its level', 'listitem [level=2]: Nested bullet'],
    ['a link', 'link "project site"'],
    // (Orca can't follow either in WebKitGTK: see reading.ts.)
    ['a cell', PLAIN ? 'paragraph: "1200"' : 'cell "1200"'],
    ['a picture with its description', PLAIN ? 'Before Picture: A blue square after.' : 'img "A blue square"'],
  ])
    check(`the tree has ${what}`, tree.includes(line), tree.includes(line) ? '' : tree)
  check('the text is in the tree once', tree.split('Annual report').length === 2 && tree.split('Last paragraph').length === 2, tree.includes('Last paragraph') ? '' : tree)

  // Every move lands the field's caret where the engine's is, on a line that's as long as the page's.
  check('the caret starts in the heading', ...said(await at(), { line: 'Annual report', next: 'A', tag: 'H1' }))
  check('Right goes on a letter', ...said(await press('ArrowRight'), { next: 'n' }))
  check('Ctrl+Right goes on to the end of the word', ...said(await press('Control+ArrowRight'), { next: ' ' }))
  const first = await press('Home', 'ArrowDown')
  check('Down goes to the next paragraph’s first line', first.line.startsWith('The quick') && first.line.length < LONG_LINE.length && first.next === 'T', JSON.stringify(first))
  const second = await press('ArrowDown')
  check('Down goes to its second line', LONG_LINE === `${first.line} ${second.line}` && second.next === second.line[0], JSON.stringify(second))
  // (WebKit takes the start of a line for the end of the one before, ahead of the space that it broke at.)
  const wrapped = async () => (await text())[1]
  await page.keyboard.type('hi')
  check('typing at the start of a line goes there', (await wrapped()) === `${first.line} hi${second.line}`, await wrapped())
  await press('Backspace', 'Backspace')
  check('and is deleted from there', (await wrapped()) === LONG_LINE, await wrapped())
  /** What WebKit says of the word at the start of the line: that it starts ahead of the space. */
  const early = (type, data) =>
    page.evaluate(([type, data]) => {
      const node = getSelection().focusNode
      const before = node.parentElement.previousSibling.previousSibling.firstChild
      const word = node.data.indexOf(' ')
      if (type === 'replace') {
        const event = new InputEvent('beforeinput', { inputType: 'insertReplacementText', data, bubbles: true, cancelable: true })
        event.getTargetRanges = () => [new StaticRange({ startContainer: before, startOffset: before.length, endContainer: node, endOffset: word })]
        document.activeElement.dispatchEvent(event)
      } else {
        // An emoji on Linux, or Korean: the text goes in the field, and then there's word of it.
        before.appendData(data)
        document.activeElement.dispatchEvent(new CompositionEvent('compositionend', { data, bubbles: true }))
      }
    }, [type, data])
  await early('write', '한')
  check('so does what an input method writes', (await wrapped()) === `${first.line} 한${second.line}`, await wrapped())
  await press('Backspace')
  await early('replace', 'Word')
  check('a corrected word keeps the space before it', (await wrapped()) === `${first.line} ${second.line.replace(/^\S+/, 'Word')}`, await wrapped())
  await press('Control+z', 'Home')
  check('undo takes the correction back', (await wrapped()) === LONG_LINE, await wrapped())

  check('End goes to the end of the line', ...said(await press('End'), { line: second.line, next: '' }))
  check('Up goes back to the first', (await press('Home', 'ArrowUp')).line === first.line)
  check('Shift+Right selects', ...said(await press('Shift+ArrowRight', 'Shift+ArrowRight'), { selected: 'Th' }))
  check('Shift+Left selects less', ...said(await press('Shift+ArrowLeft'), { selected: 'T' }))
  check('Shift+Down selects to the next line', (await press('ArrowLeft', 'Shift+ArrowDown')).selected.startsWith(first.line))
  check('a heading', ...said(await press('ArrowRight', 'Home', 'ArrowDown'), { line: 'Findings', tag: 'H2' }))
  check('a list item', ...said(await press('ArrowDown'), { line: 'First bullet', tag: 'LI' }))

  // Typing and deleting change only that text, so the element the caret is in stays.
  await page.evaluate(() => (window.__was = getSelection().focusNode.parentElement.closest('li')))
  await page.keyboard.type('My ')
  check('typed text goes in the field', ...said(await at(), { line: 'My First bullet', next: 'F' }))
  check('so does deleting', ...said(await press('Backspace', 'Backspace', 'Backspace'), { line: 'First bullet', next: 'F' }))
  check('the same element has it', await page.evaluate(() => window.__was === getSelection().focusNode.parentElement.closest('li')))
  await press('Control+z', 'Home')

  const link = await press('ArrowDown', 'ArrowDown', 'ArrowDown')
  check('a link’s line', ...said(link, { line: 'See the project site for more.' }))
  check('the first cell', ...said(await press('ArrowDown'), { line: 'Name', cell: PLAIN ? null : '1,1' }))
  check('Tab goes to the next cell', ...said(await press('Tab'), { line: 'Amount', cell: PLAIN ? null : '1,2' }))
  await press('Control+End', 'Home')
  check('the last paragraph', ...said(await at(), { line: 'Last paragraph.', next: 'L' }))

  // A screen reader or a braille display can move the caret, and the next key goes there.
  await page.evaluate(() => getSelection().collapse(getSelection().focusNode, 5))
  const moved = await settled(() => page.evaluate(() => JSON.parse(window.__docxEditor.doc.selection()).focus[1]), (v) => v === 5)
  check('the caret goes where the field’s was put', moved === 5, String(moved))
  await page.keyboard.type('X')
  check('and typing goes in there', (await text()).at(-1) === 'Last Xparagraph.', (await text()).at(-1))
  await page.evaluate(() => document.execCommand('selectAll'))
  const all = await settled(() => page.evaluate(() => JSON.parse(window.__docxEditor.doc.selection())), (s) => s.anchor[0][0] === 0 && s.focus[0][0] === 9)
  check('selecting all in the field selects the document', all.anchor[0][0] === 0 && all.focus[0][0] === 9, JSON.stringify(all))
  await press('ArrowRight')

  // The system picks a letter before it puts an accent on it.
  await press('Control+End')
  await page.keyboard.type('caf e')
  await page.evaluate(() => {
    const { focusNode, focusOffset } = getSelection()
    getSelection().setBaseAndExtent(focusNode, focusOffset - 1, focusNode, focusOffset)
    document.activeElement.dispatchEvent(new InputEvent('beforeinput', { inputType: 'insertText', data: 'é', bubbles: true, cancelable: true }))
  })
  check('an accent takes the place of its letter', (await text()).at(-1).endsWith('caf é'), (await text()).at(-1))

  // A correction says what it replaces, and can take text out without putting any in.
  const replace = (from, to, data) =>
    page.evaluate(([from, to, data]) => {
      const node = getSelection().focusNode
      const range = new StaticRange({ startContainer: node, startOffset: from, endContainer: node, endOffset: to })
      const event = new InputEvent('beforeinput', { inputType: 'insertReplacementText', data, bubbles: true, cancelable: true, targetRanges: [range] })
      if (!event.getTargetRanges().length) event.getTargetRanges = () => [range]
      document.activeElement.dispatchEvent(event)
    }, [from, to, data])
  const last = async (type) => {
    await press('Control+End', 'Enter')
    await page.keyboard.insertText(type)
  }
  await last('see teh')
  await replace(4, 7, 'the')
  check('a correction takes the place of its word', (await text()).at(-1) === 'see the', (await text()).at(-1))
  await replace(3, 7, '')
  check('one without text takes it out', (await text()).at(-1) === 'see', (await text()).at(-1))

  await press('Shift+ArrowLeft')
  await replace(2, 3, '')
  check('also when it’s selected already', (await text()).at(-1) === 'se', (await text()).at(-1))
  // In the frame after the field gets the keyboard, when the browser can have moved its selection.
  await page.evaluate(() => {
    document.activeElement.blur()
    window.__docxEditor.focus()
    const node = getSelection().focusNode
    const event = new InputEvent('beforeinput', { inputType: 'insertReplacementText', data: 'S', bubbles: true, cancelable: true })
    event.getTargetRanges = () => [new StaticRange({ startContainer: node, startOffset: 0, endContainer: node, endOffset: 1 })]
    document.activeElement.dispatchEvent(event)
  })
  check('and right after the field gets the keyboard', (await text()).at(-1) === 'Se', (await text()).at(-1))

  // Two emoji that start with the same unit.
  await last('😀😃')
  await press('ArrowLeft', 'Backspace')
  check('deleting an emoji leaves the one beside it', (await text()).at(-1) === '😃' && (await at()).line === '😃', JSON.stringify(await at()))
  /** What a system that writes in the field by itself does: puts text in, and says so after. */
  const write = (from, to, data) =>
    page.evaluate(([from, to, data]) => {
      const node = getSelection().focusNode
      node.replaceData(from, to - from, data)
      document.activeElement.dispatchEvent(new InputEvent('input', { inputType: 'insertText', bubbles: true }))
    }, [from, to, data])
  await last('😀😃 cant')
  await write(0, 2, '😁')
  check('an emoji written over another is whole', (await text()).at(-1) === '😁😃 cant', (await text()).at(-1))
  await press('End')
  await write(8, 9, '')
  check('text that’s only taken out is taken out', (await text()).at(-1) === '😁😃 can', (await text()).at(-1))

  await press('Shift+ArrowLeft', 'Shift+ArrowLeft')
  await write(6, 8, '')
  check('so is what’s selected', (await text()).at(-1) === '😁😃 c', (await text()).at(-1))
  await press('Shift+Home', 'Control+b')
  await write(0, 0, '')
  await press('Control+z')
  check('and nothing is written when nothing changed', (await text()).at(-1) === '😁😃 c' && !(await page.evaluate(() => window.__docxEditor.state.bold)), (await text()).at(-1))

  // The end of a line break, and of a paragraph that ends with a picture.
  await last('one')
  await press('Shift+Enter')
  check('a break at the end has a line after it', await page.evaluate(() => getSelection().focusNode.parentElement.closest('p').lastChild.nodeName === 'BR'))
  await page.evaluate((i) => {
    const e = window.__docxEditor
    const p = JSON.parse(e.doc.paragraphs())[i]
    e.run({ cmd: 'select', anchor: [p.path, 8], focus: [p.path, p.text.length] })
    e.run({ cmd: 'backspace', word: false })
  }, await page.evaluate(() => JSON.parse(window.__docxEditor.doc.paragraphs()).findIndex((p) => p.text.startsWith('Before '))))
  const where = () => page.evaluate(() => window.__docxEditor.doc.selection())
  const ended = await where()
  await press('ArrowLeft')
  await page.evaluate(() => {
    const p = [...document.querySelectorAll('.view[data-active=true] .wp-input p')].find((p) => p.textContent.startsWith('Before '))
    const line = p.querySelector('.wp-line')
    getSelection().collapse(line, line.childNodes.length)
  })
  check('the end of a line with a picture last is in that line', (await settled(where, (s) => s === ended)) === ended, `${await where()} ${ended}`)

  if (ENGINE === 'chromium') {
    const cdp = await context.newCDPSession(page)
    const compose = (data) => cdp.send('Input.imeSetComposition', { text: data, selectionStart: data.length, selectionEnd: data.length })
    await last('Composed here.')
    await press('Home', 'ArrowRight')
    const before = (await text()).at(-1)
    const scrolled = () => page.evaluate(() => document.querySelector('.view[data-active=true] .docx-content-mount').getBoundingClientRect().top)
    const top = await scrolled()
    await compose('か')
    await compose('かん')
    const box = await page.evaluate(() => {
      const box = document.querySelector('.view[data-active=true] .wp-field')
      const range = document.createRange()
      const node = getSelection().focusNode
      range.setStart(node, getSelection().focusOffset - 2)
      range.setEnd(node, getSelection().focusOffset)
      const [a, b] = [box.getBoundingClientRect(), range.getBoundingClientRect()]
      return { on: getComputedStyle(box).opacity, off: [a.left - b.left, a.width - b.width].map(Math.round), inside: b.top >= a.top - 4 && b.bottom <= a.bottom + 4, text: range.toString() }
    })
    check('only what’s composed shows, at the caret', box.on === '1' && box.text === 'かん' && box.off.every((v) => Math.abs(v) <= 1) && box.inside, JSON.stringify(box))
    check('composing doesn’t scroll', (await scrolled()) === top)
    await cdp.send('Input.insertText', { text: '漢' })
    check('composed text goes in once', (await text()).at(-1) === `${before[0]}漢${before.slice(1)}`, (await text()).at(-1))
    check('and the field has it', ...said(await at(), { line: `${before[0]}漢${before.slice(1)}`, next: before[1] }))
    await compose('か')
    await compose('')
    check('nothing is left of a composition that’s cancelled', (await text()).at(-1) === `${before[0]}漢${before.slice(1)}` && (await at()).line === (await text()).at(-1), JSON.stringify(await at()))
    await press('Shift+ArrowRight', 'Shift+ArrowRight')
    await compose('か')
    await cdp.send('Input.insertText', { text: 'か' })
    check('composed text takes the place of what’s selected', (await text()).at(-1) === `${before[0]}漢か${before.slice(3)}`, (await text()).at(-1))
    await press('Shift+Home', 'Control+b')
    const bold = () => page.evaluate(() => window.__docxEditor.state.bold)
    const made = await bold()
    await compose('か')
    await compose('')
    const kept = await bold()
    await press('Control+z')
    check('cancelling leaves what’s selected alone: undo takes back what was before', made && kept && !(await bold()), (await text()).at(-1))

    // The number of a heading is in the field, but not in the document's text.
    await last('Scope')
    await page.evaluate(() => {
      window.__docxEditor.run({ cmd: 'style', id: 'Heading1' })
      window.__docxEditor.run({ cmd: 'list', kind: 'numbered' })
    })
    await press('Home')
    const heading = { ...(await at()), all: await page.evaluate(() => getSelection().focusNode.parentElement.closest('h1')?.textContent) }
    await compose('か')
    await cdp.send('Input.insertText', { text: '漢' })
    check('composing goes after a heading’s number', heading.all === '1. Scope' && (await text()).at(-1) === '漢Scope', JSON.stringify([heading, (await text()).at(-1)]))
  }

  // In a long document the field stays small, and text far from the screen is there once the caret is.
  await show(long)
  const length = () => field.evaluate((el) => el.textContent.length)
  let most = await length()
  for (const [key, want] of [
    ['Control+End', /home again\.$/],
    ['Control+Home', /^Paragraph 0\. /],
  ]) {
    const got = await press(key)
    most = Math.max(most, await length())
    check(`${key} in a long document`, want.test(got.line), JSON.stringify(got))
  }
  // The page stays where it is when the field gets the keyboard, or changes, with the caret off screen.
  const scrolledTo = (y) =>
    page.evaluate(async (y) => {
      const view = document.querySelector('.view[data-active=true] .docx-viewport')
      if (y !== undefined) view.scrollTop = y
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
      return view.scrollTop
    }, y)
  await press('Control+Home', 'ArrowRight')
  const away = await scrolledTo(9000)
  await page.evaluate(() => {
    document.activeElement.blur()
    window.__docxEditor.focus()
  })
  check('getting the keyboard doesn’t scroll', away > 5000 && (await scrolledTo()) === away, `${away} ${await scrolledTo()}`)
  await page.evaluate(() => {
    const editor = window.__docxEditor
    editor.run({ cmd: 'select', anchor: [[0], 0], focus: [[0], 4] }, false)
    editor.run({ cmd: 'cut' }, false)
  })
  check('nor does text that goes', (await scrolledTo()) === away && (await text())[0].startsWith('graph 0'), `${away} ${await scrolledTo()}`)
  await press('Control+z', 'Control+Home')

  const seen = []
  for (let i = 0; i < 400; i++) {
    const { line } = await press('ArrowDown')
    seen.push(line)
    if (i % 50 === 0) most = Math.max(most, await length())
  }
  const lines = await page.evaluate(() => {
    const doc = window.__docxEditor.doc
    return JSON.parse(doc.paragraphs()).slice(0, 250).map((p) => p.text).join(' ')
  })
  check('every line on the way down is read, in order', lines.startsWith(`${(await press('Control+Home')).line} ${seen.join(' ')}`.slice(0, 20000)), seen.slice(0, 3).join(' | '))
  check('the field stays small', most < 6000, String(most))
} catch (e) {
  check('ran to the end', false, e.stack)
}
await done(browser, logs)
