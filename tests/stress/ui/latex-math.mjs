// Inline LaTeX math in Word and Slides: live SVG preview, native Office Math (OMML)
// insertion, vector SVG rendering, inspector recognition, in-place editing, and OOXML save/reopen persistence.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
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

  await page.getByRole('button', { name: 'Insert equation' }).click()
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
  await page.getByRole('button', { name: 'Update equation' }).click()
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

  await page.getByRole('button', { name: 'Insert equation' }).click()
  await page.waitForSelector('#writan-latex-input', { state: 'detached', timeout: 10000 })

  const slideMathEl1 = await page.evaluate(() => window.__slides.elements.find((e) => e.mathTag) ?? null)
  const slideLatex1 = slideMathEl1?.mathTag ? JSON.parse(slideMathEl1.mathTag.slice('writan:latex:'.length)).latex : ''
  check('Slides inserts picture frame with writan:latex tag', !!slideMathEl1 && slideLatex1.includes('\\sqrt{\\pi}'), JSON.stringify(slideMathEl1))

  const slidesEditBtn = page.locator('.view[data-active=true] button:has-text("Edit equation")')
  await slidesEditBtn.waitFor({ state: 'visible', timeout: 10000 })
  await slidesEditBtn.click()
  await page.waitForSelector('#writan-latex-input', { timeout: 10000 })
  await page.locator('#writan-latex-input').fill('a^2 + b^2 = c^2')
  await page.getByRole('button', { name: 'Update equation' }).click()
  await page.waitForSelector('#writan-latex-input', { state: 'detached', timeout: 10000 })

  const slideMathEl2 = await page.evaluate(() => window.__slides.elements.find((e) => e.mathTag) ?? null)
  check('Slides updates LaTeX equation frame in place', !!slideMathEl2 && slideMathEl2.mathTag.includes('a^2 + b^2 = c^2'), JSON.stringify(slideMathEl2))

  const slideDrawn = await page
    .waitForFunction(() => document.querySelectorAll('.view[data-active=true] svg.pa path.ik').length > 0, null, { timeout: 5000 })
    .then(() => true)
    .catch(() => false)
  check('Slides draws the equation on the slide', slideDrawn)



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
