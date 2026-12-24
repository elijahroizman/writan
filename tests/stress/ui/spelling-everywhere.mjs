// Spell checking outside Word documents and slides, with Writan's own checker the way Linux uses
// it (src/lib/spelling.ts `ownSpelling`): Markdown (code left alone), an Excel cell (a formula
// left alone), a PDF form field and LaTeX source (commands, math and labels left alone). Each
// underlines its misspelled words, and right-clicking one puts a correction in.
// The system's checker is faked (window.__spellFake): words starting "zzq" are misspelled.
// node tests/stress/ui/spelling-everywhere.mjs
import { execFileSync } from 'node:child_process'
import { existsSync, mkdirSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const ROOT = resolve(import.meta.dirname, '../../..')
if (!existsSync(join(ROOT, 'plugins/latex/dist/index.js'))) {
  execFileSync(process.execPath, [join(ROOT, 'node_modules/vite/bin/vite.js'), 'build', '--config', 'plugins/latex/vite.config.ts', '--logLevel', 'warn'], { cwd: ROOT, stdio: 'inherit' })
}

const dir = join(TMP, `spelling-everywhere-${process.pid}`)
mkdirSync(dir, { recursive: true })

/** A one-page PDF with a text field holding `value`. */
function formPdf(value) {
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DA (/Helv 0 Tf 0 g) /DR << /Font << /Helv 5 0 R >> >> >> >>',
    '<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>',
    `<< /Type /Annot /Subtype /Widget /FT /Tx /T (Comment) /V (${value}) /Rect [72 640 540 680] /F 4 /P 3 0 R /DA (/Helv 14 Tf 0 g) >>`,
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
  ]
  let out = '%PDF-1.7\n'
  const offsets = []
  objects.forEach((o, i) => {
    offsets.push(out.length)
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((o) => `${String(o).padStart(10, '0')} 00000 n \n`).join('')}`
  out += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  return Buffer.from(out, 'latin1')
}

const pdf = join(dir, 'Form.pdf')
writeFileSync(pdf, formPdf('A zzqform answer'))
const tex = join(dir, 'Essay.tex')
writeFileSync(tex, '\\documentclass{article}\n\\begin{document}\n\\section{Intro}\\label{zzqlabel}\nA zzqtypo here, $zzqmath$ and \\zzqcommand{}.\n% zzqcomment\n\\end{document}\n')

const { browser, page, logs } = await launch({
  init: () => {
    // The checker Linux uses: Writan's own, in every text field.
    Object.defineProperty(Navigator.prototype, 'platform', { get: () => 'Linux x86_64' })
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false }, previewDelay: 60 }))
    localStorage.setItem('workspace.plugins', JSON.stringify({ latex: true }))
    window.__spellFake = {
      async check(words) {
        return words.filter((w) => /^zzq/i.test(w))
      },
      async suggest(word) {
        return [`fixed${word.slice(3)}`]
      },
      async learn() {},
    }
    // TeX isn't needed: the source is what's checked.
    window.__texFake = {
      status: async () => ({ installed: true, distribution: 'Fake TeX', engines: ['pdflatex'] }),
      compile: async () => ({ pdf: null, log: '', file: 'Essay.tex' }),
    }
  },
})

/** Right-clicks the first `.selector` and picks the menu's first correction. */
async function correct(selector) {
  // A field that's clicked is checked again, which puts a new underline in the old one's place at any
  // moment: a click finds the new one, where boundingBox() gives null. Forced, since underlines let clicks through.
  await page.locator(selector).first().click({ button: 'right', force: true })
  const item = page.locator('.menu .menu-item').first()
  await item.waitFor()
  const label = await item.textContent()
  await item.click()
  return label
}

const marked = (selector) => page.locator(selector).evaluateAll((els) => els.map((e) => e.textContent))

try {
  await start(page)

  // ── Markdown: prose is checked, code isn't.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('md'))
  const md = page.locator('.cm-content').first()
  await md.waitFor()
  await md.click()
  await page.keyboard.type('Some zzqprose and `zzqcode` here.')
  await page.waitForFunction(() => document.querySelectorAll('.cm-misspelled').length === 1)
  check('Markdown underlines the misspelled word and not code', JSON.stringify(await marked('.cm-misspelled')) === '["zzqprose"]', JSON.stringify(await marked('.cm-misspelled')))
  check('Markdown leaves the web view checker off', (await md.getAttribute('spellcheck')) === 'false')
  const mdPick = await correct('.cm-misspelled')
  await page.waitForFunction(() => document.querySelector('.cm-content')?.textContent?.includes('fixedprose'))
  check('a Markdown correction replaces the word', mdPick === 'fixedprose' && (await md.textContent()).includes('Some fixedprose and'), await md.textContent())

  // ── Excel: the cell being typed in is checked; a formula isn't.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.locator('.sg-scroller').first().waitFor()
  await page.locator('.sg-scroller').first().click({ position: { x: 120, y: 40 } })
  await page.keyboard.type('A zzqcell value ')
  const editor = page.locator('textarea.sg-editor')
  await editor.waitFor()
  const inCell = '.sg-editor + .field-spelling .field-squiggle'
  await page.waitForFunction((s) => document.querySelectorAll(s).length === 1, inCell)
  check('an Excel cell underlines the misspelled word', JSON.stringify(await marked(inCell)) === '["zzqcell"]')
  // The cell's editor is opaque and stacked over the grid: the underlines go over it.
  check('the underlines paint over the cell editor', await page.evaluate(() => {
    const ed = document.querySelector('.sg-editor')
    const copy = ed.nextElementSibling
    return copy.classList.contains('field-spelling') && getComputedStyle(copy).zIndex === getComputedStyle(ed).zIndex
  }))
  check('the formula bar underlines it too', JSON.stringify(await marked('.formula-input + .field-spelling .field-squiggle')) === '["zzqcell"]')
  const cellPick = await correct(inCell)
  check('an Excel correction replaces the word', cellPick === 'fixedcell' && (await editor.inputValue()) === 'A fixedcell value ', await editor.inputValue())
  await editor.press('Escape')
  await page.locator('.sg-scroller').first().click({ position: { x: 120, y: 80 } })
  await page.keyboard.type(' =zzqformula ')
  await editor.waitFor()
  await page.waitForTimeout(800)
  check('a formula is not checked', (await page.locator('.field-squiggle').count()) === 0)
  await editor.press('Escape')

  // ── PDF form field.
  await open(page, pdf)
  const field = page.locator('.form-field.text').first()
  await field.waitFor({ timeout: 20000 })
  await field.click()
  await page.waitForFunction(() => document.querySelectorAll('.field-squiggle').length === 1)
  check('a PDF form field underlines the misspelled word', JSON.stringify(await marked('.field-squiggle')) === '["zzqform"]')
  await field.evaluate((el) => {
    window.__fieldBlurs = 0
    el.addEventListener('blur', () => window.__fieldBlurs++)
  })
  const fieldPick = await correct('.field-squiggle')
  check('a PDF form field correction replaces the word', fieldPick === 'fixedform' && (await field.inputValue()) === 'A fixedform answer', await field.inputValue())
  // Picking it doesn't take focus from the field, which would save the typo first.
  check('the PDF form field keeps focus through a correction', await page.evaluate(() => window.__fieldBlurs === 0), `${await page.evaluate(() => window.__fieldBlurs)} blurs`)

  // ── LaTeX: prose only.
  await open(page, tex)
  await page.waitForFunction(() => {
    const w = window.__workspace
    return !!w.getEditor(w.useWorkspace.getState().activeId)?.viewMode
  }, null, { timeout: 30000 })
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('split')
  })
  await page.locator('.view[data-active=true] .sp-source .cm-content').waitFor()
  await page.waitForFunction(() => document.querySelectorAll('.view[data-active=true] .sp-source .cm-misspelled').length > 0, null, { timeout: 20000 })
  await page.waitForTimeout(500)
  check('LaTeX underlines prose and not commands, math, labels or comments', JSON.stringify(await marked('.view[data-active=true] .sp-source .cm-misspelled')) === '["zzqtypo"]', JSON.stringify(await marked('.view[data-active=true] .sp-source .cm-misspelled')))
  const texPick = await correct('.view[data-active=true] .sp-source .cm-misspelled')
  check('a LaTeX correction replaces the word', texPick === 'fixedtypo' && (await page.locator('.view[data-active=true] .sp-source .cm-content').textContent()).includes('A fixedtypo here'))
} catch (e) {
  check('spelling everywhere ran', false, e.stack)
}
await done(browser, logs)
