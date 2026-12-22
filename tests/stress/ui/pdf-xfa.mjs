// A form that has its answers as XFA too loses that copy in a save once an answer changed, also
// when it asks readers to draw it from the XFA (/NeedsRendering). Picking a radio button that's
// picked already changes nothing.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

function buildPdf(rendering) {
  const stream = (dict, s) => `<< ${dict} /Length ${s.length} >>\nstream\n${s}\nendstream`
  const button = (name, y, as) => `<< /Type /Annot /Subtype /Widget /Parent 5 0 R /AS /${as} /AP << /N << /${name} 8 0 R /Off 9 0 R >> >> /Rect [72 ${y} 92 ${y + 20}] /P 3 0 R /F 4 >>`
  const objects = [
    `<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R 5 0 R] /XFA 10 0 R /DA (/Helv 10 Tf 0 g) >>${rendering ? ' /NeedsRendering true' : ''} >>`,
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R 6 0 R 7 0 R] >>',
    '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 700 272 720] /P 3 0 R /F 4 >>',
    '<< /FT /Btn /Ff 49152 /T (Color) /V /Red /Kids [6 0 R 7 0 R] >>',
    button('Red', 650, 'Red'),
    button('Blue', 600, 'Off'),
    stream('/Type /XObject /Subtype /Form /BBox [0 0 20 20]', '5 5 10 10 re f'),
    stream('/Type /XObject /Subtype /Form /BBox [0 0 20 20]', '5 5 10 10 re S'),
    stream('/OldAnswers true', '<xfa>old answer</xfa>'),
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}`
  return `${out}trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
}

mkdirSync(TMP, { recursive: true })
const { browser, page, logs } = await launch({ viewport: { width: 1200, height: 900 } })
const view = page.locator('.view[data-active="true"]')
const dirty = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).dirty)
/** The file the engine saves. */
const saved = () => page.evaluate(async () => new TextDecoder('latin1').decode(await [...window.__pdfEngines].at(-1).call('save', [])))
const openPdf = async (name, rendering) => {
  const path = join(TMP, name)
  writeFileSync(path, buildPdf(rendering), 'latin1')
  await open(page, path)
  await view.locator('.form-field').first().waitFor({ timeout: 20_000 })
}

try {
  await start(page)
  await openPdf('xfa.pdf', false)
  await view.locator('.form-field[aria-label="Color"]').first().click()
  await page.waitForTimeout(500)
  check('picking the picked radio button isn’t a change', !(await dirty()))
  check('and the XFA stays', /\/XFA[^]*\/OldAnswers|\/OldAnswers[^]*\/XFA/.test(await saved()))
  await view.locator('.form-field[aria-label="Color"]').nth(1).click()
  await page.waitForFunction(() => document.querySelectorAll('.view[data-active="true"] .form-field[aria-label="Color"]')[1]?.getAttribute('aria-pressed') === 'true')
  const picked = await saved()
  check('picking another drops the XFA', (await dirty()) && !/\/XFA|OldAnswers/.test(picked) && /\/V\/Blue/.test(picked))

  await openPdf('xfa-rendering.pdf', true)
  const name = view.locator('.form-field[aria-label="Name"]')
  await name.fill('Zq7')
  await name.press('Enter')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId).dirty)
  const filled = await saved()
  check('a form drawn from its XFA loses it too', !/\/XFA|NeedsRendering|OldAnswers/.test(filled) && filled.includes('(Zq7)'))
} finally {
  await done(browser, logs)
}
