// Pages that are copied, brought back by undo, inserted from another PDF or taken out into a file
// have the layers they had: what a hidden one holds stays hidden, the switches reach it, and so do
// the ones of whoever opens the saved file.
import '../../properties/ts-loader.mjs'
import assert from 'node:assert/strict'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { init as initPdfium } from '@embedpdf/pdfium'
import { makePdf } from '../gen/comments-pdf.mjs'
import { launch, start, open, done, TMP } from './harness.mjs'

const { packObjects } = await import('../../../src/editors/pdf/engine/pack.ts')

const stream = (dict, data) => `<< ${dict} /Length ${data.length} >>\nstream\n${data}\nendstream`
/** A square at `n`, 40 points a side. */
const square = (n) => `${40 + n * 80} 100 40 40 re f`
/**
 * Squares on a page: 0 always, 1 in Red, 2 in Blue, which is off, 3 in both together, 4 in a form
 * that's in Blue, 5 in a mark that is. `inherit`: the page tree has the resources.
 */
const layered = ({ inherit = false, names = ['Red', 'Blue'], field = false, rules = '', sets = '', more = [] } = {}) => {
  const resources = '<< /Properties << /R 6 0 R /B 7 0 R /M 8 0 R >> /XObject << /F 9 0 R >> >>'
  const content = `0 g ${square(0)}\n/OC /R BDC ${square(1)} EMC\n/OC /B BDC ${square(2)} EMC\n/OC /M BDC ${square(3)} EMC\n/F Do`
  return makePdf([
    `<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [6 0 R 7 0 R] /D << /OFF [7 0 R] /Order [(All of them) [6 0 R 7 0 R]] ${rules} >> ${sets} >> ${field ? '/AcroForm << /Fields [11 0 R] /DA (/H 12 Tf 0 g) >>' : ''} >>`,
    `<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 ${inherit ? `/Resources ${resources}` : ''} >>`,
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] /Contents 5 0 R /Annots [10 0 R ${field ? '12 0 R' : ''}] ${inherit ? '' : `/Resources ${resources}`} >>`,
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] >>',
    stream('', content),
    `<< /Type /OCG /Name (${names[0]}) >>`,
    `<< /Type /OCG /Name (${names[1]}) >>`,
    '<< /Type /OCMD /OCGs [6 0 R 7 0 R] /P /AllOn >>',
    stream('/Type /XObject /Subtype /Form /BBox [0 0 520 200] /OC 7 0 R', `0 g ${square(4)}`),
    '<< /Type /Annot /Subtype /Square /F 4 /Rect [440 100 480 140] /IC [0 0 0] /C [0 0 0] /OC 7 0 R /Contents (gone) >>',
    '<< /FT /Tx /T (Name) /Kids [12 0 R] >>',
    '<< /Type /Annot /Subtype /Widget /F 4 /Parent 11 0 R /Rect [40 40 200 60] >>',
    ...more,
  ])
}
const plain = makePdf(['<< /Type /Catalog /Pages 2 0 R >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] >>'])

const pdfium = await initPdfium()
pdfium.PDFiumExt_Init()
const { wasmExports: x } = pdfium.pdfium
/** The file as PDFium saves it, encrypted for whoever opens it with `password`. */
const locked = (text, password) => {
  const bytes = Buffer.from(text, 'latin1')
  const ptr = x.malloc(bytes.length)
  pdfium.pdfium.HEAPU8.set(bytes, ptr)
  const doc = pdfium.FPDF_LoadMemDocument(ptr, bytes.length, '')
  assert.ok(pdfium.EPDF_SetEncryption(doc, password, 'owner', 0xfffffffc))
  const writer = pdfium.PDFiumExt_OpenFileWriter()
  assert.ok(pdfium.PDFiumExt_SaveAsCopy(doc, writer))
  const size = pdfium.PDFiumExt_GetFileWriterSize(writer)
  const out = x.malloc(size)
  pdfium.PDFiumExt_GetFileWriterData(writer, out, size)
  return Buffer.from(pdfium.pdfium.HEAPU8.slice(out, out + size)).toString('latin1')
}
const packed = async (text) => Buffer.from(await packObjects(Uint8Array.from(Buffer.from(text, 'latin1')).buffer)).toString('latin1')

const files = {
  classic: layered(),
  inherited: layered({ inherit: true }),
  'with a form': layered({ field: true }),
  packed: await packed(layered()),
  encrypted: locked(layered(), ''),
  'encrypted with a password': locked(layered({ field: true }), 'secret'),
}
const passwords = { 'encrypted with a password': 'secret' }
mkdirSync(TMP, { recursive: true })
const file = join(TMP, 'layer-copies.pdf')
writeFileSync(file, layered(), 'latin1')
// The engine of the first file's tab opens the others, so the app part has one of its own.
const own = join(TMP, 'layer-copies-app.pdf')
writeFileSync(own, layered(), 'latin1')
const bare = join(TMP, 'layer-none.pdf')
writeFileSync(bare, plain, 'latin1')

const { browser, page, logs } = await launch({
  scale: 1,
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 60, kinds: {} } })),
})
const view = page.locator('.view[data-active="true"]')

/**
 * Runs steps in the engine and says which squares each page shows: a step is a method and what it's
 * for, `look` with layers by name to switch. `reopen` opens what a save or an extraction gives.
 */
const run = (file, password, steps, others = {}) =>
  page.evaluate(
    async ([file, password, steps, others]) => {
      const engine = [...window.__pdfEngines].at(-1)
      const bytes = (s) => Uint8Array.from(s, (c) => c.charCodeAt(0)).buffer
      let { pages } = await engine.call('open', [bytes(file), password])
      const out = []
      const tokens = []
      for (const [step, arg, extra] of steps) {
        const key = pages[arg]?.key
        if (step === 'duplicate') pages = (await engine.call('duplicate', [key])).pages
        else if (step === 'delete') {
          const r = await engine.call('deletePages', [[key]])
          pages = r.pages
          tokens.push(r.token)
        } else if (step === 'restore') pages = await engine.call('restorePages', [tokens.pop()])
        else if (step === 'insert') pages = (await engine.call('insertPdfs', [arg, [extra].flat().map((name) => ({ name: `${name}.pdf`, bytes: bytes(others[name]) }))])).pages
        else if (step === 'reopen') {
          const list = await engine.call('layers', [])
          const shown = Object.fromEntries(Object.entries(extra ?? {}).map(([name, on]) => [list.find((l) => l.name === name).id, on]))
          const saved = arg === 'flat' ? await engine.call('flatten', [undefined, shown]) : arg === undefined ? await engine.call('save', []) : await engine.call('extract', [arg.map((i) => pages[i].key)])
          pages = (await engine.call('open', [saved, arg === undefined || arg === 'flat' ? password : ''])).pages
        } else if (step === 'erase') {
          const [mark] = (await engine.call('annotations', [key])).filter((a) => a.raw.contents === extra)
          await engine.call('removeMarks', [key, [{ id: mark.id }]])
        } else if (step === 'uses') {
          const text = new TextDecoder('latin1').decode(await engine.call('save', []))
          out.push([...new Set([...text.matchAll(new RegExp(`${arg} (\\d+) `, 'g'))].map((m) => m[1]))])
        } else if (step === 'has') {
          const text = new TextDecoder('latin1').decode(await engine.call('save', []))
          out.push(arg.map((words) => text.includes(words)))
        } else if (step === 'rules') out.push((await engine.call('layers', [])).map((l) => [l.name, !!l.locked, l.others?.length ?? 0]))
        else if (step === 'layers') out.push((await engine.call('layers', [])).map((l) => `${l.name} ${l.shown ? 'on' : 'off'}`))
        else if (step === 'look') {
          const list = await engine.call('layers', [])
          const changes = Object.fromEntries(Object.entries(arg ?? {}).map(([name, on]) => [list.find((l) => l.name === name).id, on]))
          const all = []
          for (const p of pages) {
            const { width, height, bands } = await engine.call('render', [p.key, 1, null, null, null, changes])
            const canvas = new OffscreenCanvas(width, height)
            const g = canvas.getContext('2d')
            for (const band of bands) band.image ? g.drawImage(band.image, 0, band.y) : g.putImageData(new ImageData(new Uint8ClampedArray(band.data), width, band.height), 0, band.y)
            all.push([0, 1, 2, 3, 4, 5].filter((n) => g.getImageData(60 + n * 80, 80, 1, 1).data[0] < 100).join(''))
          }
          out.push(all.join(' '))
        }
      }
      return out
    },
    [file, password, steps, others],
  )

try {
  await start(page)
  await open(page, file)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()

  // As the file opens, 0 and 1 show. With Blue on, everything does; with Red off as well, 3 doesn't, nor 1.
  const switched = [['look'], ['look', { Blue: true }], ['look', { Red: false }], ['look', { Red: false, Blue: true }]]
  const states = (copies) => ['01', '012345', '0', '0245'].map((s) => copies.map((c) => (c ? s : '')).join(' '))
  for (const [name, bytes] of Object.entries(files)) {
    const go = (...steps) => run(bytes, passwords[name] ?? '', steps)
    assert.deepEqual(await go(...switched), states([1, 0]), `${name}: as it is`)
    assert.deepEqual(await go(['duplicate', 0], ...switched, ['duplicate', 1], ['look']), [...states([1, 1, 0]), '01 01 01 '], `${name}: a copy, and a copy of that`)
    assert.deepEqual(await go(['duplicate', 0], ['reopen'], ['layers'], ...switched), [['Red on', 'Blue off'], ...states([1, 1, 0])], `${name}: the saved file`)
    // Undo and redo of a duplicate, and of a deletion.
    assert.deepEqual(await go(['duplicate', 0], ['delete', 1], ['restore'], ['delete', 0], ['restore'], ...switched, ['reopen'], ...switched), [...states([1, 1, 0]), ...states([1, 1, 0])], `${name}: pages that came back`)
    // The page it's a copy of can go.
    assert.deepEqual(await go(['duplicate', 0], ['delete', 0], ['duplicate', 0], ...switched, ['reopen'], ['layers'], ...switched), [...states([1, 1, 0]), ['Red on', 'Blue off'], ...states([1, 1, 0])], `${name}: only copies left`)
    assert.deepEqual(await go(['duplicate', 0], ['reopen', 'flat'], ['look']), ['01 01 '], `${name}: flattened`)
    assert.deepEqual(await go(['duplicate', 0], ['reopen', 'flat', { Blue: true, Red: false }], ['look']), ['0245 0245 '], `${name}: flattened with layers switched`)
    assert.deepEqual(await go(['duplicate', 0], ['reopen', [1]], ['layers'], ...switched), [['Red on', 'Blue off'], ...states([1])], `${name}: a copy in a file of its own`)
  }

  // Pages from another PDF bring their layers.
  const others = { other: layered({ names: ['Walls', 'Wiring'] }) }
  const joined = [['layers'], ['look'], ['look', { Wiring: true }], ['look', { Walls: false }]]
  const want = [['Walls on', 'Wiring off'], ' 01 ', ' 012345 ', ' 0 ']
  assert.deepEqual(await run(plain, '', [['insert', 1, 'other'], ...joined, ['reopen'], ...joined], others), [...want, ...want], 'into a file without layers')
  assert.deepEqual(await run(plain, '', [['insert', 1, 'other'], ['reopen', 'flat'], ['look']], others), [' 01 '], 'into a file without layers, flattened')
  assert.deepEqual(await run(plain, '', [['insert', 1, 'other'], ['reopen', 'flat', { Wiring: true, Walls: false }], ['look']], others), [' 0245 '], 'into a file without layers, flattened with layers switched')
  const both = [['layers'], ['look'], ['look', { Wiring: true }], ['look', { Blue: true }]]
  for (const name of ['classic', 'packed', 'encrypted']) {
    const all = [['Red on', 'Blue off', 'Walls on', 'Wiring off'], '01  01 ', '01  012345 ', '012345  01 ']
    assert.deepEqual(await run(files[name], '', [['insert', 2, 'other'], ...both, ['reopen'], ...both], others), [...all, ...all], `into one with layers, ${name}`)
  }
  // A copy of an inserted page, with the page it's from gone; and the layers go with the last page that has them.
  assert.deepEqual(await run(plain, '', [['insert', 1, 'other'], ['duplicate', 1], ['delete', 1], ...joined, ['reopen'], ...joined], others), [...want, ...want], 'a copy of an inserted page')
  assert.deepEqual(await run(plain, '', [['insert', 1, 'other'], ['delete', 1], ['layers'], ['restore'], ...joined], others), [[], ...want], 'an inserted page that came back')

  // What else a page calls by a name (/Properties) isn't a layer: it stays in the file with a page that came back.
  const described = makePdf([
    '<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [6 0 R] /D << /OFF [6 0 R] >> >> >>',
    '<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] /Contents 5 0 R /Resources << /Properties << /L 6 0 R /MC0 7 0 R /MC1 8 0 R >> >> >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] >>',
    stream('', `0 g ${square(0)} /OC /L BDC ${square(1)} EMC /Span /MC0 BDC ${square(2)} EMC /Art /MC1 BDC ${square(3)} EMC`),
    '<< /Type /OCG /Name (Red) >>',
    '<< /ActualText (what it says) >>',
    '<< /Metadata 9 0 R >>',
    stream('/Type /Metadata /Subtype /XML', '<x:xmpmeta xmlns:x="adobe:ns:meta/">where its from</x:xmpmeta>'),
  ])
  const words = ['what it says', 'where its from']
  for (const steps of [[['delete', 0], ['restore']], [['duplicate', 0], ['delete', 0]]])
    assert.deepEqual(await run(described, '', [...steps, ['has', words], ['look']]), [[true, true], '023 '], `descriptions after ${steps.map(([step]) => step).join(' and ')}`)

  // A page with a form and a mark that was deleted: its copy is made another way, without that mark.
  assert.deepEqual(await run(files['with a form'], '', [['erase', 0, 'gone'], ['duplicate', 0], ['look'], ['look', { Blue: true }], ['reopen'], ['look']]), ['01 01 ', '01234 01234 ', '01 01 '], 'a deleted mark in a layer')

  // Layers of inserted files stay together, locked ones locked and those that go one at a time so.
  const ruled = (a, b) => layered({ names: [a, b], rules: '/Locked [6 0 R] /RBGroups [[6 0 R 7 0 R]]' })
  const rules = [['Eins', true, 1], ['Zwei', false, 1], ['Un', true, 1], ['Deux', false, 1]]
  assert.deepEqual(await run(plain, '', [['insert', 1, ['a', 'b']], ['rules'], ['reopen'], ['rules']], { a: ruled('Eins', 'Zwei'), b: ruled('Un', 'Deux') }), [rules, rules], 'what a file says about its layers')

  // A PDF can have more than one set of states, and PDFium goes by the first one that's for viewing.
  for (const [how, sets, more] of [['in the list', '<< /Intent /View /BaseState /OFF /ON [6 0 R] >>', []], ['apart', '13 0 R', ['<< /Intent /View /BaseState /OFF /ON [6 0 R] >>']]])
    assert.deepEqual(await run(layered({ sets: `/Configs [${sets}]`, more }), '', [['insert', 2, 'other'], ['look'], ['reopen'], ['layers'], ['look']], others), ['01  01 ', ['Red on', 'Blue off', 'Walls on', 'Wiring off'], '01  01 '], `another set of states, ${how}`)

  // Layers in a mask and in the letters of a Type 3 font are the document's in the saved copy.
  const deep = makePdf([
    '<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [6 0 R 7 0 R] /D << /OFF [7 0 R] >> >> >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] /Contents 4 0 R /Resources << /ExtGState << /G << /SMask << /S /Luminosity /G 5 0 R >> >> >> /Font << /T 8 0 R >> >> >>',
    stream('', `/G gs 0 g ${square(0)}`),
    stream('/Type /XObject /Subtype /Form /BBox [0 0 520 200] /Group << /S /Transparency /CS /DeviceGray >> /Resources << /Properties << /M 6 0 R >> >>', '1 g /OC /M BDC 0 0 520 200 re f EMC'),
    '<< /Type /OCG /Name (Mask) >>',
    '<< /Type /OCG /Name (Letter) >>',
    '<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1 1] /FontMatrix [1 0 0 1 0 0] /FirstChar 65 /LastChar 65 /Widths [1] /Encoding << /Differences [65 /A] >> /CharProcs << /A 9 0 R >> /Resources << /Properties << /P 7 0 R >> >> >>',
    stream('', '1 0 d0 /OC /P BDC 0 0 1 1 re f EMC'),
  ])
  assert.deepEqual(await run(deep, '', [['duplicate', 0], ['has', ['/M 6 ', '/P 7 ', '(Mask)', '(Letter)']], ['reopen'], ['layers'], ['uses', '/M'], ['uses', '/P']]), [[true, true, true, true], ['Mask on', 'Letter off'], ['6'], ['7']], 'layers in a mask and a font')

  // Without layers too, a flattened page keeps what it has from the page tree: here the drawing at 4, and the mark at 5.
  const tree = makePdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 /Resources << /XObject << /F 5 0 R >> >> >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] /Contents 4 0 R /Annots [6 0 R] >>',
    stream('', '/F Do'),
    stream('/Type /XObject /Subtype /Form /BBox [0 0 520 200]', `0 g ${square(4)}`),
    '<< /Type /Annot /Subtype /Square /F 4 /Rect [440 100 480 140] /IC [0 0 0] /C [0 0 0] >>',
  ])
  for (const [name, bytes] of Object.entries({ plain: tree, packed: await packed(tree), encrypted: locked(tree, '') }))
    assert.deepEqual(await run(bytes, '', [['look'], ['reopen', 'flat'], ['look']]), ['45', '45'], `resources of the page tree, ${name}`)

  // In the app: the switches, on the copy as well, and the section that comes with an inserted page.
  await open(page, own)
  const shows = async (number, want, why) => {
    let now
    for (let tries = 0; tries < 60; tries++) {
      now = await page.evaluate((number) => {
        const c = document.querySelector(`.view[data-active="true"] .page[data-page-number="${number}"] canvas.page-base`)
        if (!c) return null
        const k = c.width / 520
        return [0, 1, 2, 3, 4, 5].filter((n) => c.getContext('2d').getImageData(Math.round((60 + n * 80) * k), Math.round(80 * k), 1, 1).data[0] < 100).join('')
      }, number)
      if (now === want) return
      await page.waitForTimeout(100)
    }
    assert.equal(now, want, why)
  }
  await shows(1, '01', 'as the file opens')
  await view.getByRole('button', { name: 'Duplicate', exact: true }).click()
  await view.locator('.canvas-bar').getByText('/ 3', { exact: true }).waitFor()
  await shows(2, '01', 'the copy hides what the page hides')
  await view.getByRole('button', { name: 'Layers' }).click()
  await view.getByRole('switch', { name: 'Show Blue' }).click()
  await shows(1, '012345', 'a switch reaches the page')
  await shows(2, '012345', 'and the copy')
  await view.getByRole('button', { name: /^Undo/ }).click()
  await view.locator('.canvas-bar').getByText('/ 2', { exact: true }).waitFor()
  await view.getByRole('button', { name: /^Redo/ }).click()
  await view.locator('.canvas-bar').getByText('/ 3', { exact: true }).waitFor()
  await shows(2, '012345', 'after undo and redo')
  await view.getByRole('switch', { name: 'Show Red' }).click()
  await shows(2, '0245', 'and still')

  await open(page, bare)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  assert.equal(await view.getByRole('button', { name: 'Layers' }).count(), 0)
  await page.evaluate(([path, text]) => {
    window.__fake.files.set(path, Uint8Array.from(text, (c) => c.charCodeAt(0)))
    window.__fake.picked = [path]
  }, ['/tmp/layer-other.pdf', others.other])
  await view.getByRole('button', { name: 'Insert', exact: true }).click()
  await view.getByRole('button', { name: 'Layers' }).click()
  await shows(2, '01', 'an inserted page hides what it hid')
  await view.getByRole('switch', { name: 'Show Wiring' }).click()
  await shows(2, '012345', 'its layers can be switched')
  await view.getByRole('button', { name: /^Undo/ }).click()
  await view.getByRole('button', { name: 'Layers' }).waitFor({ state: 'detached' })

  // The switch of a layer that's gone does nothing to what gets its number once the tab has slept.
  const pages = view.locator('.canvas-bar')
  await pages.getByText('/ 1', { exact: true }).waitFor()
  await page.clock.install()
  await page.evaluate(() => window.__workspace.useWorkspace.getState().openUnsaved(new TextEncoder().encode('hi'), 'other.txt'))
  await page.waitForFunction(() => document.querySelector('.view[data-active="true"] .pdf-container') === null)
  await page.clock.runFor(31_000)
  await page.evaluate(() => {
    const { tabs } = window.__workspace.useWorkspace.getState()
    window.__workspace.useWorkspace.setState({ activeId: tabs.find((t) => t.title === 'layer-none').id })
  })
  for (let i = 0; i < 20; i++) await page.clock.runFor(200)
  await view.locator('.page[data-page-number="1"][data-loaded="true"]').waitFor()
  await page.clock.resume()
  const drawn = makePdf([
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 200] /Contents 4 0 R >>',
    stream('', `0 g ${square(0)} ${square(3)}`),
  ])
  await page.evaluate((text) => {
    const paths = ['/tmp/drawn-1.pdf', '/tmp/drawn-2.pdf', '/tmp/drawn-3.pdf']
    for (const path of paths) window.__fake.files.set(path, Uint8Array.from(text, (c) => c.charCodeAt(0)))
    window.__fake.picked = paths
  }, drawn)
  await view.getByRole('button', { name: 'Insert', exact: true }).click()
  await pages.getByText('/ 4', { exact: true }).waitFor()
  for (const number of [2, 3, 4]) {
    await view.locator(`.thumb[data-page="${number}"]`).click()
    await shows(number, '03', `page ${number}, inserted after the tab slept`)
  }
  console.log('Copied, restored, inserted and extracted pages keep their layers.')
} finally {
  await done(browser, logs)
}
