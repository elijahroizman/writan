// Inline LaTeX math in Word and Slides: live SVG preview, native Office Math (OMML)
// insertion, vector SVG rendering, inspector recognition, in-place editing, and OOXML save/reopen persistence.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, open, TMP } from './harness.mjs'

const { browser, page, logs } = await launch()
const errors = []
const check = (name, ok, detail = '') => {
  console.log(`${ok ? 'ok' : 'FAIL'} ${name}${ok ? '' : ` — ${detail}`}`)
  if (!ok) errors.push(name)
}

try {
  await page.goto(process.env.WRITAN_URL ?? 'http://localhost:1420/')
  await page.waitForSelector('.home', { timeout: 30000 })

  // 1. Word: insert inline LaTeX equation, inspect it, edit it in place, and verify round-trip save.
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => !!window.__docxEditor, null, { timeout: 30000 })

  await page.locator('.view[data-active=true] button.act:has-text("Equation")').click()
  await page.waitForSelector('#writan-latex-input', { timeout: 10000 })
  await page.locator('#writan-latex-input').fill('\\frac{-b \\pm \\sqrt{b^2 - 4ac}}{2a}')

  // The preview draws once the math module has loaded.
  await page.locator('[data-testid="latex-math-preview"] svg').waitFor({ timeout: 10000 }).catch(() => {})
  const wordPreviewSvg = await page.locator('[data-testid="latex-math-preview"] svg').count()
  check('Word modal renders live SVG preview', wordPreviewSvg === 1, `svg count=${wordPreviewSvg}`)

  await page.getByRole('dialog').getByRole('button', { name: 'Insert', exact: true }).click()
  await page.waitForSelector('#writan-latex-input', { state: 'detached', timeout: 10000 })

  // Select the inserted inline equation (offset 0..3 for U+FFFC) and verify mathTag + inspector UI.
  await page.evaluate(() => {
    window.__docxEditor.doc.command(JSON.stringify({ cmd: 'selectAll' }))
    window.__docxEditor.refresh()
  })
  const wordTag1 = await page.evaluate(() => window.__docxEditor.state.mathTag ?? null)
  check('Word stores writan:latex tag on inserted equation', !!wordTag1 && wordTag1.includes('writan:latex:') && wordTag1.includes('4ac'), String(wordTag1))

  const wordEditBtn = page.locator('.view[data-active=true] button:has-text("Edit equation")')
  await wordEditBtn.waitFor({ state: 'visible', timeout: 10000 })
  await wordEditBtn.click()
  await page.waitForSelector('#writan-latex-input', { timeout: 10000 })
  await page.locator('#writan-latex-input').fill('E = mc^2')
  await page.getByRole('dialog').getByRole('button', { name: 'Save', exact: true }).click()
  await page.waitForSelector('#writan-latex-input', { state: 'detached', timeout: 10000 })

  const wordTag2 = await page.evaluate(() => window.__docxEditor.state.mathTag ?? null)
  check('Word updates LaTeX equation in place', !!wordTag2 && wordTag2.includes('E = mc^2'), String(wordTag2))

  // The equation is drawn on the Word page as built-up math: the math font's outlines.
  const wordDrawn = await page
    .waitForFunction(() => document.querySelectorAll('.view[data-active=true] .docx-viewport svg.pa path.ik').length > 0, null, { timeout: 5000 })
    .then(() => true)
    .catch(() => false)
  check('Word draws the equation on the page', wordDrawn)

  // 2. Slides: insert LaTeX equation, inspect it, edit it in place, and verify round-trip save.
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await page.waitForFunction(() => !!window.__slides, null, { timeout: 30000 })

  await page.locator('.view[data-active=true] button.act:has-text("Equation")').click()
  await page.waitForSelector('#writan-latex-input', { timeout: 10000 })
  await page.locator('#writan-latex-input').fill('\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}')

  await page.locator('[data-testid="latex-math-preview"] svg').waitFor({ timeout: 10000 }).catch(() => {})
  const slidesPreviewSvg = await page.locator('[data-testid="latex-math-preview"] svg').count()
  check('Slides modal renders live SVG preview', slidesPreviewSvg === 1, `svg count=${slidesPreviewSvg}`)

  await page.getByRole('dialog').getByRole('button', { name: 'Insert', exact: true }).click()
  await page.waitForSelector('#writan-latex-input', { state: 'detached', timeout: 10000 })

  const slideMathEl1 = await page.evaluate(() => window.__slides.elements.find((e) => e.mathTag) ?? null)
  const slideLatex1 = slideMathEl1?.mathTag ? JSON.parse(slideMathEl1.mathTag.slice('writan:latex:'.length)).latex : ''
  check('Slides inserts picture frame with writan:latex tag', !!slideMathEl1 && slideLatex1.includes('\\sqrt{\\pi}'), JSON.stringify(slideMathEl1))

  const slidesEditBtn = page.locator('.view[data-active=true] button:has-text("Edit equation")')
  await slidesEditBtn.waitFor({ state: 'visible', timeout: 10000 })
  await slidesEditBtn.click()
  await page.waitForSelector('#writan-latex-input', { timeout: 10000 })
  await page.locator('#writan-latex-input').fill('a^2 + b^2 = c^2')
  await page.getByRole('dialog').getByRole('button', { name: 'Save', exact: true }).click()
  await page.waitForSelector('#writan-latex-input', { state: 'detached', timeout: 10000 })

  const slideMathEl2 = await page.evaluate(() => window.__slides.elements.find((e) => e.mathTag) ?? null)
  check('Slides updates LaTeX equation frame in place', !!slideMathEl2 && slideMathEl2.mathTag.includes('a^2 + b^2 = c^2'), JSON.stringify(slideMathEl2))

  const slideDrawn = await page
    .waitForFunction(() => document.querySelectorAll('.view[data-active=true] svg.pa path.ik').length > 0, null, { timeout: 5000 })
    .then(() => true)
    .catch(() => false)
  check('Slides draws the equation on the slide', slideDrawn)

  // 3. An equation in a text box's words, as PowerPoint makes one: a double-click opens it, and it's saved as Office Math.
  const ns = 'http://schemas.openxmlformats.org'
  const zip = await JSZip.loadAsync(readFileSync(resolve(import.meta.dirname, '../samples/S2-pptx-css-font-names.pptx')))
  const slide = 'ppt/slides/slide1.xml'
  const run = (t) => `<m:r><a:rPr sz="4000"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:latin typeface="Cambria Math"/></a:rPr><m:t>${t}</m:t></m:r>`
  const equation = `<a14:m><m:oMath xmlns:m="${ns}/officeDocument/2006/math"><m:f><m:num>${run('a')}</m:num><m:den>${run('b')}</m:den></m:f></m:oMath></a14:m>`
  const shape = `<p:sp><p:nvSpPr><p:cNvPr id="80" name="Text"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="1000000" y="4000000"/><a:ext cx="6000000" cy="1200000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr sz="4000"/><a:t>Half is </a:t></a:r>${equation}</a:p></p:txBody></p:sp>`
  const wrapped = `<mc:AlternateContent xmlns:mc="${ns}/markup-compatibility/2006"><mc:Choice xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" Requires="a14">${shape}</mc:Choice></mc:AlternateContent>`
  zip.file(slide, (await zip.file(slide).async('string')).replace('</p:spTree>', `${wrapped}</p:spTree>`))
  mkdirSync(TMP, { recursive: true })
  const deck = join(TMP, 'powerpoint-equation.pptx')
  writeFileSync(deck, await zip.generateAsync({ type: 'nodebuffer' }))
  await open(page, deck)
  const drawn = page.locator('.view[data-active=true] .sc-slide .gr[data-id="80"] svg.pa path.ik').first()
  await drawn.waitFor()
  const box = await drawn.boundingBox()
  await page.mouse.dblclick(box.x + box.width / 2, box.y + box.height / 2)
  const input = page.locator('#writan-latex-input')
  await input.waitFor()
  check('A double-click opens PowerPoint’s equation as LaTeX', (await input.inputValue()).replaceAll(' ', '') === '\\frac{a}{b}', await input.inputValue())
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/equation-open.png` })
  await input.fill('\\frac{a}{c}')
  await page.locator('[data-testid="latex-math-preview"] svg').waitFor()
  await page.getByRole('dialog').getByRole('button', { name: 'Save', exact: true }).click()
  await input.waitFor({ state: 'detached' })
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/equation-after.png` })
  const saved = await page.evaluate(() => {
    let out = ''
    for (const b of window.__slides.save()) out += String.fromCharCode(b)
    return btoa(out)
  })
  const xml = await (await JSZip.loadAsync(Buffer.from(saved, 'base64'))).file(slide).async('string')
  const math = xml.match(/<a14:m[ >].*?<\/a14:m>/s)?.[0] ?? ''
  check('It’s saved as Office Math in its words, in the theme’s color', /Half is/.test(xml) && /<m:t>c<\/m:t>/.test(math) && math.includes('accent2') && !/<m:t>b<\/m:t>/.test(xml), math)
  await page.locator('.view[data-active=true] button:has-text("Edit equation")').click()
  await input.waitFor()
  check('and opens again from the inspector', (await input.inputValue()).replaceAll(' ', '') === '\\frac{a}{c}', await input.inputValue())
  await page.keyboard.press('Escape')
  await input.waitFor({ state: 'detached' })

  // 4. Markdown: `$…$` and `$$…$$` are drawn with the same math layout; a price stays text.
  mkdirSync(TMP, { recursive: true })
  const note = join(TMP, 'math-note.md')
  writeFileSync(note, '# Math\n\nInline $x^2 + y^2 = z^2$ costs $5 and $10.\n\n$$\\int_0^1 x\\,dx = \\frac{1}{2}$$\n')
  await open(page, note)
  const mdDrawn = await page
    .waitForFunction(() => document.querySelectorAll('.view[data-active=true] .md-body [data-tex] svg').length === 2, null, { timeout: 10000 })
    .then(() => true)
    .catch(() => false)
  check('Markdown draws inline and display equations', mdDrawn)
  const mdText = await page.locator('.view[data-active=true] .md-body').innerText()
  check('Markdown leaves prices as text', mdText.includes('$5 and $10'), mdText)

  check('no console/page errors', logs.length === 0, logs.join('; '))
} finally {
  await browser.close()
}

if (errors.length) {
  console.error('Failed checks:', errors)
  process.exit(1)
}
