// A picture in a Word document can be edited in the Images editor from every place it can be, with and without text
// around it: saving there puts the edited picture back in that place, in the document and in its file, as one step.
import JSZip from 'jszip'
import { check, done, inspectorTab, launch, settled, start } from './harness.mjs'

const { browser, page, logs } = await launch({ scale: 1 })
page.setDefaultTimeout(8000)
const view = page.locator('.view[data-active="true"]')
const run = (cmd) => page.evaluate((cmd) => window.__docxEditor.run(cmd), cmd)
const tabs = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => ({ id: t.id, picture: !!t.embeddedIn, dirty: t.dirty })))
const wrapping = view.locator('label.field:visible', { has: page.locator('.field-label', { hasText: /^Text wrapping$/ }) }).locator('select')

/** The pictures the file shows, by the part whose markup names them: each its width and height. */
const shown = async (id) => {
  const bytes = await page.evaluate(async (id) => [...(await window.__workspace.getEditor(id).getBytes())], id)
  const zip = await JSZip.loadAsync(Uint8Array.from(bytes))
  const out = []
  for (const part of Object.keys(zip.files).filter((n) => /^word\/[a-z]+\d*\.xml$/.test(n))) {
    const rels = await zip.file(part.replace('word/', 'word/_rels/') + '.rels')?.async('string')
    for (const [, rid] of (await zip.file(part).async('string')).matchAll(/<a:blip [^>]*r:embed="([^"]+)"/g)) {
      const target = new RegExp(`<Relationship (?=[^>]*Id="${rid}")[^>]*Target="([^"]+)"`).exec(rels)[1]
      const png = Buffer.from(await zip.file(target.startsWith('/') ? target.slice(1) : `word/${target}`).async('uint8array'))
      out.push(`${part.slice(5).replace(/\d*\.xml$/, '')} ${png.readUInt32BE(16)}×${png.readUInt32BE(20)}`)
    }
  }
  return [...new Set(out)].join(', ')
}

/** How to get to each place, and the part of the file its text is in. */
const PLACES = {
  body: ['document', async () => {}],
  'table cell': ['document', async () => {
    await run({ cmd: 'insertTable', rows: 2, cols: 2 })
    await run({ cmd: 'select', anchor: [[0, 1, 1, 0], 0], focus: [[0, 1, 1, 0], 0] })
  }],
  header: ['header', () => run({ cmd: 'editHeaderFooter', page: 0, which: 'header' })],
  footer: ['footer', () => run({ cmd: 'editHeaderFooter', page: 0, which: 'footer' })],
  footnote: ['footnotes', () => run({ cmd: 'insertNote', kind: 'footnote' })],
  endnote: ['endnotes', () => run({ cmd: 'insertNote', kind: 'endnote' })],
  'text box': ['document', async () => {
    await inspectorTab(page, 'Insert')
    await view.getByRole('button', { name: 'Text box', exact: true }).click()
    await page.waitForFunction(() => window.__docxEditor.state.textBox)
  }],
}
/** A picture stays in line with the text in these, whatever text wrapping is picked. */
const IN_LINE = ['footnote', 'endnote', 'text box']

const edit = async (place, { wrapped = false, left = false } = {}) => {
  const [part, go] = PLACES[place]
  const name = `${place}${wrapped ? ', with text around it' : ''}${left ? ', left meanwhile' : ''}`
  await page.evaluate(() => {
    window.__last = window.__docxEditor
    window.__workspace.useWorkspace.getState().newDocument('docx')
  })
  await page.waitForFunction(() => window.__docxEditor !== window.__last && window.__docxEditor?.sizes.length)
  const id = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  try {
    await go()
    await page.evaluate(async () => {
      const c = Object.assign(document.createElement('canvas'), { width: 60, height: 30 })
      c.getContext('2d').fillRect(0, 0, 60, 30)
      const blob = await new Promise((r) => c.toBlob(r))
      window.__docxEditor.doc.insertImage(new Uint8Array(await blob.arrayBuffer()), 'image/png', 60, 30)
      window.__docxEditor.refresh()
      window.__docxEditor.focus()
    })
    await page.keyboard.press('Shift+ArrowLeft')
    await page.waitForFunction(() => window.__docxEditor.state.image)
    if (wrapped) {
      await wrapping.selectOption('square')
      await page.waitForFunction(() => window.__docxEditor.state.drawing && window.__docxEditor.state.image)
    }
    const before = await shown(id)
    await view.getByRole('button', { name: 'Edit', exact: true }).click()
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.embeddedIn))
    // Back in the body, the text box or the header isn't open any more.
    if (left) await page.evaluate(() => ['leaveTextBox', 'exitHeaderFooter'].forEach((cmd) => window.__docxEditor.run({ cmd })))
    await view.locator('button[title^="Turn right"]').click()
    await settled(tabs, (all) => all.find((t) => t.picture)?.dirty)
    await page.keyboard.press('ControlOrMeta+s')
    const saved = await settled(async () => (await page.getByRole('alertdialog').count()) ? 'refused' : (await tabs()).find((t) => t.picture).dirty ? '' : 'saved', (s) => s)
    if (saved === 'refused') await page.getByRole('alertdialog').getByRole('button').first().click()
    const after = await shown(id)
    check(name, before === `${part} 60×30` && saved === 'saved' && after === `${part} 30×60`, `${before} → ${saved} → ${after}`)
    if (saved === 'saved') {
      await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
      const undone = await shown(id)
      if (undone !== before) check(`${name}: one undo takes it back`, false, undone)
    }
  } catch (err) {
    check(name, false, err.message.split('\n')[0])
  }
  await page.evaluate((id) => {
    const drop = (t) => t.id === id || t.embeddedIn === id
    window.__workspace.useWorkspace.setState((s) => ({ tabs: s.tabs.filter((t) => !drop(t)), activeId: s.tabs.find((t) => !drop(t))?.id ?? null }))
  }, id)
}

try {
  await start(page)
  for (const place of Object.keys(PLACES)) {
    await edit(place)
    if (!IN_LINE.includes(place)) await edit(place, { wrapped: true })
  }
  for (const place of ['header', 'text box']) await edit(place, { left: true })
} finally {
  await done(browser, logs)
}
