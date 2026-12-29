// The link popover in a Word document: adding a link to selected words, changing it and taking it out.
// SHOTS=dir saves screenshots.
import { launch, start, check, done, settled } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch()
page.setDefaultTimeout(8000)
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  await page.locator('.docx-page:visible').first().click({ position: { x: 300, y: 200 } })
  await page.keyboard.type('Harbor')
  const popup = page.getByRole('dialog', { name: 'Link', exact: true })
  const address = popup.getByRole('textbox', { name: 'Address' })
  const links = () => page.evaluate(() => [...document.querySelectorAll('.docx-page-content [data-link]')].map((e) => e.dataset.link).join())
  const open = async () => {
    await page.evaluate(() => {
      const e = window.__docxEditor
      const { path } = JSON.parse(e.doc.paragraphs())[0]
      e.run({ cmd: 'select', anchor: [path, 0], focus: [path, 6] })
      e.focus()
    })
    await page.locator('.act:visible', { hasText: /^Link$/ }).click()
    await popup.waitFor()
  }
  const becomes = async (what, want) => {
    const now = await settled(links, (l) => l === want)
    check(what, now === want, now)
  }

  await open()
  check('the address has focus and Apply starts disabled', (await address.evaluate((e) => e === document.activeElement)) && (await popup.getByRole('button', { name: 'Apply' }).isDisabled()))
  await address.press('Enter')
  check('Enter leaves a blank address open', await address.isVisible())
  await address.fill('example.com')
  if (shots) await popup.screenshot({ path: `${shots}/link-edit.png` })
  await popup.getByRole('button', { name: 'Apply' }).click()
  await becomes('an address gets its scheme', 'https://example.com')
  await open()
  if (shots) await popup.screenshot({ path: `${shots}/link-shown.png` })
  await popup.getByRole('button', { name: 'Edit link' }).click()
  check('a link opens as it is', (await address.inputValue()) === 'https://example.com', await address.inputValue())
  await address.fill('writan.org')
  await address.press('Enter')
  await becomes('Enter changes it', 'https://writan.org')
  await open()
  await page.keyboard.press('Escape')
  await popup.waitFor({ state: 'detached' })
  await open()
  await popup.getByRole('button', { name: 'Edit link' }).click()
  await address.fill('discard.example')
  await popup.getByRole('button', { name: 'Cancel' }).press('Enter')
  await popup.waitFor({ state: 'detached' })
  await becomes('Enter on Cancel discards the change', 'https://writan.org')
  await open()
  await popup.getByRole('button', { name: 'Edit link' }).click()
  await address.press('Escape')
  await popup.waitFor({ state: 'detached' })
  check('Escape leaves it as it was', (await links()) === 'https://writan.org', await links())
  await open()
  await popup.getByRole('button', { name: 'Remove link' }).click()
  await becomes('and it can be taken out', '')
} catch (e) {
  check('ran to the end', false, String(e.stack ?? e).slice(0, 800))
}
await done(browser, logs)
