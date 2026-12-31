// A picture in a Word document, a slide or a Markdown file opens in the Images editor, and saving
// there puts the edited picture back in the document as one change its undo takes back. No file
// is written. SHOTS=dir saves the screenshots for a pull request.
import assert from 'node:assert/strict'
import { mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { BASE, launch, shot, tabs } from './harness.mjs'

const shots = process.env.SHOTS
if (shots) mkdirSync(shots, { recursive: true })
const { browser, page, logs } = await launch({ viewport: { width: 1400, height: 900 } })
const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const view = '.view[data-active="true"]'

/** A wide picture, so turning it changes its shape. */
const picture = () =>
  page.evaluate(async () => {
    const c = document.createElement('canvas')
    c.width = 160
    c.height = 80
    const ctx = c.getContext('2d')
    ctx.fillStyle = '#2f7de1'
    ctx.fillRect(0, 0, 160, 80)
    ctx.fillStyle = '#ffd60a'
    ctx.fillRect(10, 10, 60, 30)
    const blob = await new Promise((resolve) => c.toBlob(resolve, 'image/png'))
    return Array.from(new Uint8Array(await blob.arrayBuffer()))
  })

/** Right-clicks a picture and picks an item of its menu. */
async function pick(picture, item) {
  // By place, as a slide's canvas is over its pictures.
  await picture.scrollIntoViewIfNeeded()
  const at = await picture.boundingBox()
  await page.mouse.click(at.x + at.width / 2, at.y + at.height / 2, { button: 'right' })
  await page.getByRole('menuitem', { name: item, exact: true }).click()
}

/** The size of the picture on the clipboard, once Copy image has put one there. */
async function copied(picture) {
  await page.evaluate(() => {
    navigator.clipboard.write = async ([item]) => void (window.__copied = await item.getType('image/png'))
    window.__copied = null
  })
  await pick(picture, 'Copy image')
  await page.waitForFunction(() => window.__copied, null, { timeout: 5000 })
  return page.evaluate(async () => {
    const { width, height } = await createImageBitmap(window.__copied)
    return `${width}x${height}`
  })
}

const pictureTab = async () => (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.embeddedIn))) ?? null
const written = () => page.evaluate(() => window.__fake.writes.length)

let firstOwner = null

/** In the picture's tab: turn it right, then save it back into its document. */
async function turnAndSave(owner) {
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.embeddedIn), null, { timeout: 5000 })
  const tab = await pictureTab()
  assert.equal(tab.embeddedIn, owner, 'the picture tab belongs to its document')
  assert.equal(tab.path, null, 'the picture has no file')
  await page.locator(`${view} button[title^="Turn right"]`).click()
  await page.waitForFunction((id) => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === id)?.dirty, tab.id)
  if (shots && owner === firstOwner) {
    await shot(page, join(shots, 'picture-unsaved-titlebar.png'), '.titlebar')
    await shot(page, join(shots, 'picture-unsaved.png'), `${view} .img-viewer`)
  }
  await page.keyboard.press(`${mod}+s`)
  await page.waitForFunction((id) => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === id)?.dirty === false, tab.id, { timeout: 15000 })
  return tab
}

async function closePicture(tab) {
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), tab.id)
  assert.equal(await pictureTab(), null)
}

try {
  await page.goto(BASE, { waitUntil: 'domcontentloaded' })
  await page.waitForFunction(() => window.__workspace, null, { timeout: 30000 })
  const writesBefore = await written()

  // ── Word: double-click the picture.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForFunction(() => !!window.__docxEditor, null, { timeout: 30000 })
  const word = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  firstOwner = word
  const png = await picture()
  await page.evaluate((bytes) => {
    const e = window.__docxEditor
    e.doc.insertImage(new Uint8Array(bytes), 'image/png', 160, 80)
    e.refresh()
  }, png)
  const img = page.locator(`${view} .docx-page img`).first()
  await img.waitFor({ timeout: 15000 })
  await img.click()
  await page.waitForFunction(() => !!window.__docxEditor.state.image, null, { timeout: 10000 })
  if (shots) await shot(page, join(shots, 'word-image-section.png'), `${view} .pane.right`)
  const before = await page.evaluate(() => window.__docxEditor.state.image)
  assert.equal(await copied(img), '160x80', 'Copy image puts the picture on the clipboard')
  await img.dblclick()
  await page.waitForTimeout(300)
  assert.equal(await pictureTab(), null, 'a double-click doesn’t open it')
  await pick(img, 'Edit image')
  const wordPicture = await turnAndSave(word)
  if (shots) await shot(page, join(shots, 'picture-tab.png'), '.titlebar')
  const after = await page.evaluate(() => window.__docxEditor.state.image)
  assert.notEqual(after.media, before.media, 'Word shows the edited picture')
  assert.equal(after.widthEmu, before.widthEmu, 'the picture keeps its width')
  assert.ok(Math.abs(after.heightEmu - before.widthEmu * 2) < 2, `the turned picture is twice as tall as wide: ${JSON.stringify(after)}`)
  assert.equal((await tabs(page)).find((t) => t.id === word).dirty, true, 'the document has an unsaved change')
  // Saving again with nothing new changes nothing in the document.
  await page.keyboard.press(`${mod}+s`)
  await page.waitForTimeout(300)
  assert.equal((await page.evaluate(() => window.__docxEditor.state.image)).media, after.media, 'a second save adds nothing')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), word)
  if (shots) await shot(page, join(shots, 'word-after.png'), `${view} .docx-page img`)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  const undone = await page.evaluate(() => window.__docxEditor.state.image)
  assert.equal(undone?.media, before.media, 'one undo takes the whole edit back')
  assert.equal(undone?.heightEmu, before.heightEmu)
  // The picture tab still saves into the document after the undo: its picture is found by what it was.
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), wordPicture.id)
  await turnAndSave(word)
  const again = await page.evaluate(() => window.__docxEditor.state.image)
  assert.ok(again.media !== before.media && again.media !== after.media, 'the picture saves again after an undo')
  assert.ok(Math.abs(again.heightEmu - before.heightEmu) < 2, `turned twice, the picture is wide again: ${JSON.stringify(again)}`)
  await closePicture(wordPicture)

  // Closing the menu with a click beside it gives the keyboard back to the document.
  await img.click({ button: 'right' })
  await page.locator('.menu-backdrop').click({ position: { x: 120, y: 500 }, timeout: 3000 })
  assert.equal(await page.evaluate(() => document.activeElement?.getAttribute('aria-label')), 'Document', 'the document has the focus after the menu closes')
  // Text over a picture that's behind it stays selected.
  await page.evaluate(async () => {
    const e = window.__docxEditor
    e.run({ cmd: 'undo' })
    await e.loadCommands()
    e.run({ cmd: 'shape', draft: { do: 'wrap', to: 'behind' } })
    e.focus()
  })
  await page.keyboard.press('Escape')
  await page.keyboard.type('Over the picture')
  await page.keyboard.press(`${mod}+a`)
  const over = await page.locator(`${view} .docx-page`).getByText('Over the picture').first().boundingBox()
  await page.mouse.click(over.x + 20, over.y + over.height / 2, { button: 'right' })
  assert.ok(await page.evaluate(([x, y]) => document.elementsFromPoint(x, y).some((el) => el.closest('.im')), [over.x + 20, over.y + over.height / 2]), 'the picture is behind the text')
  assert.ok(await page.evaluate(() => window.__docxEditor.state.hasSelection && !window.__docxEditor.state.image), 'a right-click on text over a picture leaves it selected')
  await page.keyboard.press('Escape')

  // ── PowerPoint
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length > 0, null, { timeout: 30000 })
  const deck = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  await page.evaluate(async (bytes) => {
    const items = new DataTransfer()
    items.items.add(new File([new Uint8Array(bytes)], 'chart.png', { type: 'image/png' }))
    const slide = document.querySelector('.view[data-active="true"] textarea[aria-label="Slide"]')
    slide.focus()
    slide.dispatchEvent(new ClipboardEvent('paste', { clipboardData: items, bubbles: true, cancelable: true }))
  }, png)
  await page.waitForFunction(() => window.__slides.elements.some((e) => e.type === 'image'), null, { timeout: 10000 })
  const slidePicture = page.locator(`${view} .sc-slide .im img`).first()
  assert.equal(await copied(slidePicture), '160x80', 'PowerPoint: Copy image puts the picture on the clipboard')
  await pick(slidePicture, 'Edit image')
  await closePicture(await turnAndSave(deck))

  // ── Markdown: a picture written into the text as a data: URI.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('md'))
  const notes = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  await page.locator(`${view} .cm-content`).waitFor({ timeout: 15000 })
  const uri = `data:image/png;base64,${Buffer.from(png).toString('base64')}`
  await page.locator(`${view} .cm-content`).click()
  // The same picture twice, and once in code: editing the second picture edits the second.
  await page.keyboard.insertText(`Before\n\n![first](${uri})\n\n\`${uri}\` ![chart](${uri})\n`)
  await page.locator(`${view} .canvas-bar button[title^="Edit with preview"]`).click()
  const mdImg = page.locator(`${view} .md-preview img`).nth(1)
  await mdImg.waitFor({ timeout: 15000 })
  const source = () => page.evaluate(async (id) => new TextDecoder().decode(await window.__workspace.getEditor(id).getBytes()), notes)
  const mdBefore = await source()
  await pick(mdImg, 'Edit image')
  const mdPicture = await turnAndSave(notes)
  const mdAfter = await source()
  assert.ok(mdAfter.includes(`![first](${uri})`) && !mdAfter.includes(`![chart](${uri})`) && /!\[chart\]\(data:image\/png;base64,[^)]+\)/.test(mdAfter), 'the text holds the edited picture, in the second place only')
  assert.ok(mdAfter.includes(`\`${uri}\``), 'the code is left as it was')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), notes)
  // The preview renders after the text changes. Undone before it shows the edited picture, the wait
  // for the old one below would pass at once, and the edited one could still land under the right-click.
  await page.waitForFunction(([v, u]) => (document.querySelectorAll(`${v} .md-preview img`)[1]?.getAttribute('src') ?? u) !== u, [view, uri], { timeout: 10000 })
  await page.locator(`${view} .cm-content`).click()
  await page.keyboard.press(`${mod}+z`)
  assert.equal(await source(), mdBefore, 'one undo takes the whole edit back')
  // The picture the undo brought back is still the one in that tab.
  await page.waitForFunction(([v, u]) => document.querySelectorAll(`${v} .md-preview img`)[1]?.getAttribute('src') === u, [view, uri], { timeout: 10000 })
  await pick(mdImg, 'Edit image')
  await page.waitForFunction((id) => window.__workspace.useWorkspace.getState().activeId === id, mdPicture.id, { timeout: 10000 })
  assert.equal(await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.filter((t) => t.embeddedIn).length), 1, 'no second tab for the same picture')
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), mdPicture.id)
  await turnAndSave(notes)
  const mdAgain = await source()
  assert.ok(mdAgain !== mdBefore && mdAgain.includes(`![first](${uri})`), 'the picture saves again after an undo')
  // The first picture, the same as the second was, opens in a tab of its own.
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), notes)
  await pick(page.locator(`${view} .md-preview img`).first(), 'Edit image')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.filter((t) => t.embeddedIn).length === 2, null, { timeout: 10000 })
  const other = (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.filter((t) => t.embeddedIn))).find((t) => t.id !== mdPicture.id)
  await page.evaluate((id) => window.__workspace.useWorkspace.getState().closeTab(id), other.id)

  // Closing the document closes its picture first (the document then asks about its own changes).
  await page.evaluate((id) => void window.__workspace.useWorkspace.getState().closeTab(id), notes)
  await page.waitForFunction((id) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.id === id), mdPicture.id, { timeout: 10000 })

  assert.equal(await written(), writesBefore, 'no file was written')
  console.log('ok edit-picture')
} catch (e) {
  for (const l of logs) console.log(' ', l)
  console.error(e)
  await browser.close()
  process.exit(1)
}
await browser.close()
