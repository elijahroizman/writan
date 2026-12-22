// WebKitGTK's paste event leaves pictures out, so on Linux the desktop app reads the clipboard
// itself when a paste into Word or PowerPoint has nothing else. The clipboard is faked here.
// Text, and what Writan copied, paste as they were. SHOTS=dir saves screenshots.
import { join } from 'node:path'
import { launch, start, check, done, shot, dialogText } from './harness.mjs'

const { browser, page, logs } = await launch({
  // Any computer can run this as Linux.
  init: () => Object.defineProperty(navigator, 'platform', { get: () => 'Linux x86_64' }),
})
const view = '.view[data-active="true"]'

/** Pastes at the document with only `data` in the event, as WebKitGTK does. */
const paste = (data = {}, emptyFile = false) =>
  page.evaluate(
    ({ view, data, emptyFile }) => {
      const transfer = new DataTransfer()
      if (emptyFile) transfer.items.add(new File([], 'image.png', { type: 'image/png' }))
      for (const [type, value] of Object.entries(data)) transfer.setData(type, value)
      document.querySelector(`${view} [data-engine-input]`).dispatchEvent(new ClipboardEvent('paste', { clipboardData: transfer, bubbles: true, cancelable: true }))
    },
    { view, data, emptyFile },
  )
const reads = () => page.evaluate(() => window.__fake.calls.filter((c) => c === 'clipboard_picture').length)
const wordPictures = () => page.locator(`${view} .docx-page img`).count()
const slidePictures = () => page.evaluate(() => window.__slides.elements.filter((e) => e.type === 'image').length)
const becomes = async (count, want) => {
  for (let i = 0; i < 50; i++) {
    if ((await count()) === want) return true
    await page.waitForTimeout(100)
  }
  return false
}

try {
  await start(page)
  await page.evaluate(() => {
    const real = window.__TAURI_INTERNALS__.invoke
    const c = document.createElement('canvas')
    c.width = 320
    c.height = 160
    const ctx = c.getContext('2d')
    ctx.fillStyle = '#2f7de1'
    ctx.fillRect(0, 0, 320, 160)
    window.__clipboard = 'picture'
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd !== 'clipboard_picture') return real(cmd, args, opts)
      window.__fake.calls.push(cmd)
      if (window.__clipboard === 'stuck') throw 'The app the picture was copied from didn’t send it.'
      if (window.__clipboard === 'empty') return new ArrayBuffer(0)
      return (await new Promise((resolve) => c.toBlob(resolve, 'image/png'))).arrayBuffer()
    }
  })
  const clipboard = (what) => page.evaluate((w) => (window.__clipboard = w), what)

  for (const [name, kind, own, pictures] of [
    ['Word', 'docx', 'application/x-workspace-word', wordPictures],
    ['PowerPoint', 'pptx', 'application/x-workspace-slides', slidePictures],
  ]) {
    await clipboard('picture')
    await page.evaluate((k) => window.__workspace.useWorkspace.getState().newDocument(k), kind)
    await page.waitForSelector(`${view} [data-engine-input]`, { state: 'attached' })
    const had = await pictures()
    // A picture copied in a browser has its HTML beside it.
    await paste(kind === 'docx' ? {} : { 'text/html': '<img src="https://example.com/a.png" alt="A">' })
    check(`${name}: a paste event without the picture still pastes it`, await becomes(pictures, had + 1), `${await pictures()} pictures`)
    if (process.env.SHOTS) await shot(page, join(process.env.SHOTS, `${kind}.png`), view)

    // WebKitGTK 2.54 gives an empty file for a JPEG.
    await paste({}, true)
    check(`${name}: an empty file is the clipboard’s picture`, await becomes(pictures, had + 2), `${await pictures()} pictures`)

    const read = await reads()
    await paste({ 'text/plain': 'just text', 'text/html': '<p>just text</p><img src="x.png">' })
    // Cells copied in LibreOffice, whose text WebKitGTK leaves out.
    await paste({ 'text/html': '<table><tr><td>Apples</td></tr></table>' })
    await paste({ [own]: '[]' })
    await paste({ 'text/uri-list': 'file:///tmp/a.png' })
    await page.waitForTimeout(300)
    check(`${name}: text, Writan’s own copy or a file never asks for the picture`, (await reads()) === read && (await pictures()) === had + 2)
    if (kind === 'docx') check('Word: the text is pasted', (await page.locator(`${view} .docx-page`).first().textContent()).includes('just text'))

    await clipboard('empty')
    await paste()
    await page.waitForTimeout(300)
    check(`${name}: an empty clipboard adds nothing`, (await reads()) === read + 1 && (await pictures()) === had + 2)

    await clipboard('stuck')
    await paste()
    await page.waitForSelector('text=Couldn’t paste the picture')
    check(`${name}: a picture that never comes says why`, (await dialogText(page))?.includes('didn’t send it'))
    await page.keyboard.press('Enter')
  }
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
