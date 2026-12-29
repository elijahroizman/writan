// Text pasted on a slide keeps its formatting: from a slide, a Word document, a web page and other apps' HTML. And
// ⇧⌘V (Ctrl+Shift+V) pastes it plain, also in Word.
import { check, done, launch, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 1000 } })
try {
  await start(page)
  const open = async (kind) => {
    await page.evaluate((kind) => window.__workspace.useWorkspace.getState().newDocument(kind), kind)
    await page.waitForFunction((kind) => (kind === 'pptx' ? window.__slides?.slides?.length === 2 : window.__docxEditor), kind)
    return page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  }
  const show = (id) => page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), id)
  const input = page.locator('[data-engine-input]:visible').first()
  const key = (k) => page.keyboard.press(`ControlOrMeta+${k}`)
  const run = (command) => page.evaluate((c) => window.__slides.run(c), command)
  const deck = await open('pptx')
  await page.evaluate(() => (window.__deck = window.__slides))
  await run({ cmd: 'setActive', index: 1 })

  /** Pastes `data` with nothing selected, and says what's in the new box: words with their marks. */
  const pasted = async (data) => {
    await run({ cmd: 'endEdit' })
    await run({ cmd: 'selectFrames', ids: [] })
    if (data)
      await page.evaluate((data) => {
        const transfer = new DataTransfer()
        for (const [type, value] of Object.entries(data)) transfer.setData(type, value)
        document.querySelector('[data-engine-input]').dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
      }, data)
    return said()
  }
  /** What's selected on the slide. */
  const said = () =>
    page.evaluate(() => {
      const copied = JSON.parse(window.__deck.doc.copyRich() || '{"rich":[]}').rich
      const run = (r) => {
        const marks = [r.bold && 'b', r.italic && 'i', r.underline && 'u', r.strike && 's', r.script, r.size !== 18 && r.size, r.color?.toLowerCase(), r.highlight && `on ${r.highlight.toLowerCase()}`, !/Helvetica|Calibri|Arial/.test(r.font) && r.font, r.link]
        return `${r.text}${marks.some(Boolean) ? `[${marks.filter(Boolean).join(' ')}]` : ''}`
      }
      return copied.map((p) => (p.list ? `${p.list.numbered ? '#' : '*'}${p.list.level} ` : '') + (p.align ? `(${p.align}) ` : '') + p.runs.map(run).join('|'))
    })
  const same = (what, got, want) => check(what, JSON.stringify(got) === JSON.stringify(want), JSON.stringify(got))

  const html = (body, head = '') => ({ 'text/html': `<html><head>${head}</head><body><!--StartFragment-->${body}<!--EndFragment--></body></html>`, 'text/plain': 'plain' })
  // As Chromium copies a web page: each element with the style it had there.
  const web = await pasted(
    html(
      `<meta charset="utf-8"><p style="color: rgb(31, 35, 40); font-family: -apple-system, sans-serif; background-color: rgb(255, 255, 255);">Read <strong style="font-weight: 600;">this</strong>,\n   <em>that</em> and <a href="https://example.com/a" style="color: rgb(9, 105, 218); text-decoration: underline;">there</a></p>
       <ul><li>One<ol><li>Deep</li></ol></li><li><p>Two</p></li></ul><p style="text-align: center">H<sub>2</sub>O <span style="color:#c00; font-size: 32px; font-family: Georgia, serif; background-color: yellow">big</span></p>`,
    ),
  )
  same('text from a web page keeps its formatting', web, ['Read |this[b]|, |that[i]| and |there[https://example.com/a]', '*0 One', '#1 Deep', '*0 Two', '(center) H|2[sub]|O |big[24 cc0000 on ffff00 Georgia]'])
  if (shots) await page.screenshot({ path: `${shots}/formatted-text.png` })
  await run({ cmd: 'undo' })
  // Word's, with its formatting in a style sheet and its lists written as paragraphs.
  const word = await pasted(
    html(
      `<p class=MsoNormal>Plain <b>bold<o:p></o:p></b></p><p class=MsoListParagraph style='mso-list:l0 level1 lfo1'><![if !supportLists]><span style='font-family:Symbol'><span style='mso-list:Ignore'>·<span style='font:7.0pt "Times New Roman"'>&nbsp;&nbsp; </span></span></span><![endif]>First</p>
       <p class=MsoListParagraph style='mso-list:l1 level2 lfo2'><![if !supportLists]><span style='mso-list:Ignore'>2.<span>&nbsp; </span></span><![endif]>Second</p>`,
      `<style><!-- /* Font */ @font-face {font-family:Aptos;} p.MsoNormal, li.MsoNormal {margin:0in; font-size:12.0pt; font-family:"Aptos",sans-serif;} --></style>`,
    ),
  )
  same('text from Microsoft Word keeps its formatting and lists', word, ['Plain [12 Aptos]|bold[b 12 Aptos]', '*0 First', '#1 Second'])
  await run({ cmd: 'undo' })
  same('a table becomes lines with tabs', await pasted(html('<table>\n<tr>\n<td>a</td> <td><p>b</p></td></tr><tr><td></td><td><b>d</b></td></tr></table>')), ['a\tb', '\t|d[b]'])
  await run({ cmd: 'undo' })
  same('HTML without words pastes as the plain text', await pasted({ 'text/html': '<img src="x.png">', 'text/plain': 'plain' }), ['plain'])
  await run({ cmd: 'undo' })
  same('a line break at the end of a span stays', await pasted(html('<p><span>one<br></span>two<br></p><p><br></p><p>three</p>')), ['one\ntwo', '', 'three'])
  await run({ cmd: 'undo' })
  // HTML made to be slow to read.
  const began = Date.now()
  for (const css of ['a'.repeat(2e6), '/*'.repeat(1e6), '@'.repeat(2e6), 'a{'.repeat(1e6), Array.from({ length: 1e5 }, (_, i) => `p{--p${i}:1}`).join('')]) {
    await pasted(html(`${'<br>'.repeat(2e4)}x${' '.repeat(1e5)}y`, `<style>${css}</style>`))
    await run({ cmd: 'undo' })
  }
  check('hostile HTML doesn’t hold it up', Date.now() - began < 20_000, `${Date.now() - began} ms`)
  await pasted(html('<p onclick="x()">a<script>window.__ran = 1</script><img src=x onerror="window.__ran = 1"></p>'))
  check('nothing in it runs', (await page.evaluate(() => window.__ran)) === undefined)
  await run({ cmd: 'undo' })

  // From one slide to another, with the keys.
  const rich = [
    { runs: [{ text: 'Some ' }, { text: 'red', bold: true, color: 'c00000', size: 30 }, { text: ' and ' }, { text: 'site', link: 'https://example.com/' }] },
    { runs: [{ text: 'Point' }], list: { numbered: false, level: 0 } },
  ]
  await run({ cmd: 'selectFrames', ids: [] })
  await run({ cmd: 'pasteRich', rich, text: null })
  const formatted = ['Some |red[b 30 c00000]| and |site[https://example.com/]', '*0 Point']
  same('the box to copy from', await said(), formatted)
  const box = await page.evaluate(() => window.__deck.state.frames[0])
  await run({ cmd: 'beginEdit', id: Number(box), x: null, y: null })
  await run({ cmd: 'selectAllText' })
  await input.focus()
  await key('c')
  await run({ cmd: 'setActive', index: 0 })
  await input.focus()
  await key('v')
  same('text keeps its formatting on another slide', await said(), formatted)
  await run({ cmd: 'undo' })
  await key('Shift+v')
  same('and is plain with Shift', await said(), ['Some red and site', 'Point'])
  await run({ cmd: 'undo' })

  await run({ cmd: 'selectFrames', ids: [Number((await page.evaluate(() => window.__deck.elements))[0].id)] })
  await key('c')
  await run({ cmd: 'selectFrames', ids: [] })
  await key('Shift+v')
  same('a copied shape is only its words with Shift', await said(), ['Presentation title'])
  await run({ cmd: 'undo' })

  // To a Word document, and back.
  await run({ cmd: 'setActive', index: 1 })
  await run({ cmd: 'selectFrames', ids: [Number(box)] })
  await key('c')
  const doc = await open('docx')
  await input.focus()
  await key('v')
  const inWord = () =>
    page.evaluate(() => {
      window.__docxEditor.run({ cmd: 'selectAll' })
      return JSON.parse(window.__docxEditor.doc.copyRich())
    })
  const there = await inWord()
  const red = there[0]?.runs[1]
  check('text from a slide keeps its formatting in Word', there.length >= 2 && red?.text === 'red' && red.bold && red.size === 30 && /c00000/i.test(red.color) && there[0].runs[3].link === 'https://example.com/' && there[1].list?.numbered === false, JSON.stringify(there))
  if (shots) await page.screenshot({ path: `${shots}/formatted-text-word.png` })
  await input.focus()
  await key('c')
  await show(deck)
  await run({ cmd: 'selectFrames', ids: [] })
  await input.focus()
  await key('v')
  const back = await said()
  check('and from Word on a slide', /^Some.*\|red\[b 30 c00000.*site\[.*https:\/\/example.com\/\]$/.test(back[0]) && back[1].startsWith('*0 Point'), JSON.stringify(back))
  await show(doc)
  await inWord()
  await input.focus()
  await key('Shift+v')
  const plain = await inWord()
  check('Shift pastes plain text in Word', plain.every((p) => !p.list && p.runs.every((r) => !r.bold && !r.link)), JSON.stringify(plain))
} finally {
  await done(browser, logs)
}
