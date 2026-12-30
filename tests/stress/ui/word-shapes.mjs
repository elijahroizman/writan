// How text goes around pictures and shapes in a Word document, their fill, line and effects, new shapes and text boxes,
// cropping and editing a picture it goes around, and picking one shape in a group, from the inspector and by mouse, and in
// the saved file. SHOTS=dir saves screenshots.
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { BASE, check as report, done, inspectorTab, launch, open, TMP } from './harness.mjs'

const check = (name, ok, detail) => report(name, ok, ok ? '' : JSON.stringify(detail))
const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
page.setDefaultTimeout(8000)
const run = (cmd) => page.evaluate((c) => window.__docxEditor.run(c), cmd)
const shot = (name) => shots && page.screenshot({ path: join(shots, `${name}.png`) })
const bytes = async () =>
  Buffer.from(
    await page.evaluate(async () => {
      const s = window.__workspace.useWorkspace.getState()
      return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
    }),
  )
const xml = async () => (await JSZip.loadAsync(await bytes())).file('word/document.xml').async('string')
const section = (name) => page.locator('section.section:visible', { has: page.locator('.section-title', { hasText: new RegExp(`^${name}$`) }) })
const select_ = (name) => page.locator('label.field:visible', { has: page.locator('.field-label', { hasText: new RegExp(`^${name}$`) }) }).locator('select')
const info = () => page.evaluate(() => JSON.parse(window.__docxEditor.doc.shapeInfo() ?? 'null'))
const drawn = () => page.evaluate(() => window.__docxEditor.overlay.drawing)
const infoIs = (key, value) => page.waitForFunction(([k, v]) => JSON.parse(window.__docxEditor.doc.shapeInfo() ?? 'null')?.[k] === v, [key, value])
/** Clicks a point of a page. */
const clickAt = async (p, x, y) => {
  const at = await page.evaluate(([p, x, y]) => window.__docxEditor.toClient(p, x, y), [p, x, y])
  await page.mouse.click(at.x, at.y)
}

try {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Water comes and goes in the harbor, and with it the boats that wait for the tide. '.repeat(9).trim())
  await page.keyboard.press('Enter')
  await page.keyboard.type('Every boat has a pilot, and every pilot has a tide of their own. '.repeat(9).trim())

  // A picture in the text, that the text then goes around.
  await run({ cmd: 'select', anchor: [[0], 40], focus: [[0], 40] })
  await page.evaluate(async () => {
    const c = Object.assign(document.createElement('canvas'), { width: 160, height: 100 })
    const g = c.getContext('2d')
    g.fillStyle = '#7aa7c7'
    g.fillRect(0, 0, 160, 100)
    g.fillStyle = '#31566e'
    g.fillRect(0, 70, 160, 30)
    const blob = await new Promise((r) => c.toBlob(r))
    window.__docxEditor.doc.insertImage(new Uint8Array(await blob.arrayBuffer()), 'image/png', 160, 100)
    window.__docxEditor.refresh()
  })
  await run({ cmd: 'select', anchor: [[0], 40], focus: [[0], 41] })
  await select_('Text wrapping').waitFor()
  check('a new picture is in the text', (await select_('Text wrapping').inputValue()) === 'inline', '')
  await select_('Text wrapping').selectOption({ label: 'Square' })
  await infoIs('wrap', 'square')
  check('it’s still selected, and can be dragged', (await drawn())?.[6].floating, await drawn())
  await select_('Text goes on').selectOption({ label: 'Left side' })
  await infoIs('side', 'left')
  await select_('Shadow').selectOption({ index: 1 }).catch(async () => {
    await section('Effects').getByRole('button').first().click()
    await select_('Shadow').selectOption({ index: 1 })
  })
  const xml1 = await xml()
  check('the file has Word’s wrapping and shadow', xml1.includes('<wp:wrapSquare wrapText="left"/>') && xml1.includes('<a:outerShdw '), xml1.slice(0, 2500))
  await select_('Text wrapping').selectOption({ label: 'In line with text' })
  await page.waitForFunction(() => window.__docxEditor.state.image && !window.__docxEditor.state.drawing)
  check('and it goes back in the text', !(await xml()).includes('wrapSquare'), '')
  await page.keyboard.press('ControlOrMeta+z')
  await infoIs('wrap', 'square')

  // Crop it on the page, from the left: what's left of it stays where it is.
  const image = () => page.evaluate(() => window.__docxEditor.state.image)
  const crop = async (by) => {
    const was = await drawn()
    const button = page.getByRole('button', { name: 'Crop', exact: true })
    // Scrolling ends a crop, so the inspector does that first.
    await button.scrollIntoViewIfNeeded()
    await page.waitForTimeout(100)
    await button.click()
    const handle = await page.locator('.crop-handle.w').boundingBox()
    const [x, y] = [handle.x + handle.width / 2, handle.y + handle.height / 2]
    await page.mouse.move(x, y)
    await page.mouse.down()
    await page.mouse.move(x + by, y, { steps: 4 })
    await page.mouse.up()
    await shot('cropping')
    await page.locator('.crop-bar').getByRole('button', { name: 'Done', exact: true }).click()
    await page.waitForFunction((w) => window.__docxEditor.overlay.drawing?.[3] < w - 1, was[3])
    const now = await drawn()
    const right = (b) => b[1] + b[3]
    check('cropping it moves only that side', Math.abs(right(now) - right(was)) < 1 && Math.abs(now[2] - was[2]) < 1 && Math.abs(now[4] - was[4]) < 1, [was, now])
    return (await image()).crop.left
  }
  await shot('floating')
  const cut = await crop(40)
  check('a picture beside the text can be cropped', cut > 10 && (await xml()).includes('<a:srcRect l="'), cut)
  // Edit it, which gives it another shape, and put it back.
  const edit = async () => {
    const [before, doc] = [await image(), await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)]
    await page.getByRole('button', { name: 'Edit', exact: true }).click()
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.embeddedIn))
    await page.locator('.view[data-active="true"] button[title^="Turn right"]').click()
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.embeddedIn)?.dirty)
    await page.keyboard.press('ControlOrMeta+s')
    await page.waitForFunction((media) => window.__docxEditor.state.image?.media !== media, before.media)
    await page.evaluate((doc) => {
      const s = window.__workspace.useWorkspace.getState()
      s.closeTab(s.activeId)
      s.activate(doc)
    }, doc)
    return [before, await image()]
  }
  const [old, edited] = await edit()
  check('…and edited: it keeps its width and takes its new shape, whole', edited.widthEmu === old.widthEmu && Math.abs(edited.heightEmu / edited.widthEmu - 1.6) < 0.01 && edited.crop.left === 0, [old, edited])
  await shot('edited')

  // A text box, typed in right away.
  await run({ cmd: 'select', anchor: [[1], 0], focus: [[1], 0] })
  await inspectorTab(page, 'Insert')
  await page.getByRole('button', { name: 'Text box', exact: true }).click()
  await page.waitForFunction(() => window.__docxEditor.state.textBox)
  await page.keyboard.type('High tide is at noon')
  await infoIs('kind', 'shape')
  await select_('Fill').selectOption({ label: 'Gradient' })
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.shapeInfo())?.looks.fill?.kind === 'gradient')
  await page.keyboard.press('Escape')
  const xml2 = await xml()
  check('a text box has its text and its fill', xml2.includes('High tide is at noon') && xml2.includes('txBox="1"') && xml2.includes('<a:gradFill'), xml2.slice(-3000))

  // A shape from the gallery, made another one.
  await run({ cmd: 'select', anchor: [[1], 60], focus: [[1], 60] })
  await inspectorTab(page, 'Insert')
  await page.getByRole('button', { name: 'Shape', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Oval', exact: true }).waitFor()
  await shot('gallery')
  await page.getByRole('menuitem', { name: 'Oval', exact: true }).click()
  await infoIs('preset', 'ellipse')
  await select_('Text wrapping').selectOption({ label: 'Tight' })
  await infoIs('wrap', 'tight')
  await page.getByRole('button', { name: 'Change shape', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Diamond', exact: true }).click()
  await infoIs('preset', 'diamond')
  const box = await drawn()
  await clickAt(box[0], box[1] + box[3] / 2, box[2] + box[4] / 2)
  await page.waitForFunction(() => window.__docxEditor.state.textBox)
  await page.keyboard.type('Tide')
  await page.keyboard.press('Escape')
  await shot('shapes')
  check('a shape can have text', (await xml()).includes('<w:t>Tide</w:t>'), '')

  const file = join(TMP, 'shapes.docx')
  writeFileSync(file, await bytes())
  await open(page, file)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length && JSON.parse(window.__docxEditor.doc.paragraphs()).length > 1)
  const again = await xml()
  check('it’s all there once it’s opened again', ['prst="diamond"', 'High tide is at noon', '<wp:wrapTight', '<a:outerShdw '].every((p) => again.includes(p)), again.slice(0, 2000))
  // The picture's anchor is where its paragraph said it was.
  await run({ cmd: 'select', anchor: [[0], 40], focus: [[0], 41] })
  await page.evaluate(() => {
    window.__docxEditor.doc.pickDrawing(0)
    window.__docxEditor.refresh()
  })
  const reopened = await crop(20)
  const [, twice] = await edit()
  check('…and the picture can be cropped and edited again', reopened > 5 && Math.abs(twice.heightEmu / twice.widthEmu - 0.625) < 0.01, [reopened, twice])

  // A picture in the text of a footer is picked with a click and cropped, as in the body.
  await run({ cmd: 'editHeaderFooter', page: 0, which: 'footer' })
  await page.evaluate(async () => {
    const c = Object.assign(document.createElement('canvas'), { width: 160, height: 120 })
    c.getContext('2d').fillRect(0, 0, 160, 120)
    const blob = await new Promise((r) => c.toBlob(r))
    window.__docxEditor.doc.insertImage(new Uint8Array(await blob.arrayBuffer()), 'image/png', 160, 120)
    window.__docxEditor.refresh()
  })
  // Where it shows, and then the caret beside it.
  const [, fromLeft, fromTop, across] = await page.evaluate(() => {
    window.__docxEditor.runAndReveal({ cmd: 'select', anchor: [[0], 0], focus: [[0], 1] })
    return window.__docxEditor.overlay.image ?? []
  })
  await page.waitForTimeout(200)
  await run({ cmd: 'select', anchor: [[0], 1], focus: [[0], 1] })
  await clickAt(0, fromLeft + across / 2, fromTop + 6)
  const footed = await page.evaluate(() => [window.__docxEditor.state.headerFooter, !!window.__docxEditor.state.image, window.__docxEditor.overlay.image?.[3]])
  check('a click on a picture in a footer picks it', footed[0] === 'footer' && footed[1] && footed[2] === 160, footed)
  const cropIt = page.getByRole('button', { name: 'Crop', exact: true })
  await cropIt.scrollIntoViewIfNeeded()
  await page.waitForTimeout(100)
  await cropIt.click()
  const grip = await page.locator('.crop-handle.w').boundingBox()
  await page.mouse.move(grip.x + grip.width / 2, grip.y + grip.height / 2)
  await page.mouse.down()
  await page.mouse.move(grip.x + grip.width / 2 + 40, grip.y + grip.height / 2, { steps: 4 })
  await page.mouse.up()
  await shot('footer-crop')
  await page.locator('.crop-bar').getByRole('button', { name: 'Done', exact: true }).click()
  const cropped = await page.evaluate(() => window.__docxEditor.state.image?.crop.left)
  check('…and can be cropped there', cropped > 10, cropped)
  await run({ cmd: 'exitHeaderFooter' })

  // A group from Word: a click picks it, and another the shape in it.
  const one = (x, color) =>
    `<wps:wsp><wps:cNvPr id="${x}" name="One"/><wps:cNvSpPr/><wps:spPr><a:xfrm><a:off x="${x}" y="0"/><a:ext cx="900000" cy="900000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="${color}"/></a:solidFill></wps:spPr><wps:bodyPr/></wps:wsp>`
  const group = `<w:p><w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="2" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>0</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="1900000" cy="900000"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="1" name="Group"/><wp:cNvGraphicFramePr/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup"><wpg:wgp><wpg:cNvGrpSpPr/><wpg:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="1900000" cy="900000"/><a:chOff x="0" y="0"/><a:chExt cx="1900000" cy="900000"/></a:xfrm></wpg:grpSpPr>${one(0, 'FF0000')}${one(1000000, 'FF0000')}</wpg:wgp></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>`
  const zip = await JSZip.loadAsync(await bytes())
  const plain = (await zip.file('word/document.xml').async('string')).replace(/<w:body>[\s\S]*?(?=<w:sectPr[\s\S]*?<\/w:body>)/, `<w:body>${group}`)
  const spaces = 'xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"'
  zip.file('word/document.xml', plain.replace('<w:document ', `<w:document ${plain.includes('xmlns:wpg=') ? '' : spaces} `))
  const grouped = join(TMP, 'group.docx')
  writeFileSync(grouped, await zip.generateAsync({ type: 'nodebuffer' }))
  await open(page, grouped)
  await page.waitForFunction(() => window.__docxEditor?.sizes.length && window.__docxEditor.doc.paragraphs().length < 400)
  await clickAt(0, 130, 130)
  await infoIs('kind', 'group')
  await page.waitForTimeout(600)
  await clickAt(0, 130, 130)
  await infoIs('kind', 'shape')
  const inside = await drawn()
  check('a second click picks the shape in a group', inside[6].inside && Math.round(inside[3]) === 94, inside)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'shape', draft: { do: 'looks', patch: { fill: { kind: 'color', hex: '#00B050' } } } }))
  await select_('Fill').scrollIntoViewIfNeeded()
  await shot('group')
  const changed = await xml()
  check('only that one changes', changed.includes('00B050') && changed.includes('FF0000'), changed.slice(-2500))
  // It moves and sizes by mouse and by key, and the group goes on fitting what's in it.
  const near = (a, b) => Math.abs(a - b) < 1.5
  const drag = async (from, by) => {
    const at = await page.evaluate((p) => window.__docxEditor.toClient(...p), from)
    await page.mouse.move(at.x, at.y)
    await page.mouse.down()
    await page.mouse.move(at.x + by[0] / 2, at.y + by[1] / 2, { steps: 3 })
    await page.mouse.move(at.x + by[0], at.y + by[1], { steps: 3 })
    await page.mouse.up()
    await page.waitForTimeout(200)
  }
  const zoom = await page.evaluate(() => window.__docxEditor.toClient(0, 100, 0).x - window.__docxEditor.toClient(0, 0, 0).x) / 100
  const [p, x, y, w, h] = await drawn()
  await drag([p, x + w / 2, y + h / 2], [60 * zoom, 130 * zoom])
  const moved = await drawn()
  check('a shape in a group is dragged', moved[6].inside && near(moved[1], x + 60) && near(moved[2], y + 130) && near(moved[3], w), { was: [x, y, w, h], moved })
  await drag([p, moved[1] + w, moved[2] + h], [40 * zoom, 20 * zoom])
  const sized = await drawn()
  check('and sized by a corner', near(sized[1], moved[1]) && near(sized[3], w + 40) && near(sized[4], h + 20), { moved, sized })
  await page.keyboard.press('Shift+ArrowRight')
  await page.waitForTimeout(100)
  check('and the arrow keys move it', near((await drawn())[1], sized[1] + 10), await drawn())
  const wide = await xml()
  const [, cy] = /<wp:extent cx="(\d+)" cy="(\d+)"/.exec(wide).slice(1).map(Number)
  check('the group is as big as what’s in it', near(cy / 9525, 130 + h + 20) && near(Number(/<a:chOff x="(\d+)"/.exec(wide)[1]) / 9525, 70), { cy, xml: wide.slice(900, 2200) })

  // Filled with a picture.
  const png = join(TMP, 'fill.png')
  writeFileSync(png, Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAIAAAACUFjqAAAAEklEQVR4nGM4kWaMBzGMSuNAAJASY0nM7qO/AAAAAElFTkSuQmCC', 'base64'))
  await page.evaluate((path) => void (window.__fake.picked = path), png)
  await select_('Fill').selectOption({ label: 'Picture' })
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.shapeInfo() ?? 'null')?.looks.fill?.kind === 'picture')
  await page.waitForTimeout(300)
  await shot('group-picture')
  const saved = await JSZip.loadAsync(await bytes())
  const filled = await saved.file('word/document.xml').async('string')
  const id = /<a:blipFill[^>]*><a:blip r:embed="([^"]+)"/.exec(filled)?.[1]
  const rel = (await saved.file('word/_rels/document.xml.rels').async('string')).match(/<Relationship [^>]*>/g).find((r) => r.includes(`Id="${id}"`))
  check('a shape is filled with a picture', !!rel?.includes('/relationships/image"') && !!saved.file(`word/${/Target="([^"]+)"/.exec(rel)[1]}`), { rel, filled: filled.slice(-2000) })
  check('and it’s on the page', (await page.locator('.docx-page image, .docx-page [style*="blob:"], .docx-page img').count()) > 0, '')
  await page.keyboard.press('ControlOrMeta+z')
  await page.waitForFunction(() => JSON.parse(window.__docxEditor.doc.shapeInfo() ?? 'null')?.looks.fill?.kind === 'color')

  await page.keyboard.press('Delete')
  const left = await xml()
  check('and only that one is deleted', !left.includes('00B050') && left.includes('FF0000'), left.slice(-2500))
} catch (e) {
  await shot('failed')
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
