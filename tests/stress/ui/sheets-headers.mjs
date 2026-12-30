// Headers and footers with text that looks different and pictures: the dialog makes them, the file has them in
// Excel's codes, and they print.
import JSZip from 'jszip'
import { launch, start, check, done } from './harness.mjs'

const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAgAAAAECAIAAAA8r+mnAAAAEklEQVR42mP8z8BQz0AEYBxVSF+FAP5FDvcfRYWgAAAAAElFTkSuQmCC', 'base64')
const { browser, page, logs } = await launch()
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length)
  await page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: 'x' }))
  const view = page.locator('.view[data-active="true"]')
  const dialog = page.getByRole('dialog', { name: 'Header and footer' })
  const setup = () => page.evaluate(() => window.__sheets.pageSetup(0).texts)
  const tool = (name) => dialog.getByRole('button', { name, exact: true })
  const open = () => view.getByRole('button', { name: 'Header and footer…' }).click()
  const close = async () => {
    await tool('Done').click()
    await dialog.waitFor({ state: 'detached' })
  }
  await view.getByRole('button', { name: 'Page setup' }).click()

  await page.evaluate(async () => {
    await window.__sheets.loadCommands()
    window.__sheets.run({ cmd: 'pageSetup', sheet: 0, patch: { texts: { oddFooter: '&L&O&HOld' } } })
  })
  await open()
  const center = dialog.getByLabel('Header, center')
  await center.click()
  await page.keyboard.type('Sales report')
  await page.keyboard.press('Home')
  for (let i = 0; i < 5; i++) await page.keyboard.press('Shift+ArrowRight')
  await tool('Bold').click()
  await tool('Underline').click()
  check('the buttons say how what’s selected looks', (await tool('Bold').getAttribute('aria-pressed')) === 'true')
  await page.keyboard.press('End')
  check('and what isn’t selected stays as it was', (await tool('Bold').getAttribute('aria-pressed')) === 'false')
  await page.keyboard.press('Enter')
  await tool('Page number').click()
  await page.keyboard.type(' of 9')
  await dialog.getByLabel('Footer, left').click()
  await page.keyboard.press('End')
  await page.keyboard.type(' one')
  const left = dialog.getByLabel('Header, left')
  await left.click()
  await page.evaluate((bytes) => {
    window.__fake.files.set('/logo.png', new Uint8Array(bytes))
    window.__fake.picked = '/logo.png'
  }, [...PNG])
  await tool('Picture…').click()
  await dialog.getByLabel('W', { exact: true }).waitFor()
  check('a picture goes where someone was typing', (await left.innerText()) === '&[Picture]', await left.innerText())
  await dialog.getByLabel('W', { exact: true }).fill('1')
  await dialog.getByLabel('W', { exact: true }).press('Enter')
  if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT })
  await close()
  const made = await setup()
  check('it’s all in Excel’s codes', made.usual[0] === '&L&G&C&U&"-,Bold"Sales&U&"-,Regular" report\n&P of 9', JSON.stringify(made.usual[0]))
  check('codes it doesn’t show stay', made.usual[1] === '&L&O&HOld one', JSON.stringify(made.usual[1]))
  check('the picture keeps its shape', made.pictures.LH?.width === 72 && made.pictures.LH.height === 36, JSON.stringify(made.pictures))

  const zip = await JSZip.loadAsync(new Uint8Array(await page.evaluate(() => [...window.__sheets.save()])))
  const vml = await zip.file(/vmlDrawing\d+\.vml$/)[0]?.async('string')
  check('the file has the picture as Excel does', /<v:shape [^>]*id="LH"/.test(vml ?? '') && zip.file(/^xl\/media\//).length === 1 && /<legacyDrawingHF /.test(await zip.file('xl/worksheets/sheet1.xml').async('string')))

  const printed = await page.evaluate(async () => {
    const root = document.getElementById('print-root')
    return new Promise((resolve) => {
      window.print = () => resolve({ text: root.textContent, images: [...root.querySelectorAll('img')].map((i) => i.naturalWidth), bold: [...root.querySelectorAll('span')].filter((s) => Number(getComputedStyle(s).fontWeight) >= 600).map((s) => s.textContent) })
      void window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).print()
    })
  })
  check('and it prints', printed.images.join() === '8' && printed.bold.join('') === 'Sales' && printed.text.includes('1 of 9'), JSON.stringify(printed))

  await open()
  check('opening it again shows how it looks', (await center.evaluate((el) => getComputedStyle(el.querySelector('span')).fontWeight)) === '700')
  await left.fill('')
  await close()
  const after = await setup()
  check('taking the picture’s text out takes the picture out', !Object.keys(after.pictures).length && !after.usual[0].includes('&G'), JSON.stringify(after))
  await page.evaluate(() => window.__sheets.run({ cmd: 'undo' }))
  check('undo brings it back', !!(await setup()).pictures.LH)
} finally {
  await done(browser, logs)
}
