// Home's Recent cards show a preview drawn while each file was open (src/lib/previews). It is
// kept across reloads without being drawn again, and goes when the file leaves Recent: removed
// from Recent, aged out under "Keep recent files", or with the whole history cleared.
import { resolve } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const SAMPLES = resolve(import.meta.dirname, '../samples')
const md = resolve(SAMPLES, 'S1-markdown-latin1.md')
const docx = resolve(SAMPLES, 'S2-docx-css-font-names.docx')
const pptx = resolve(SAMPLES, 'L1-layout-check.pptx')
const image = resolve(SAMPLES, '../../fixtures/ocr/letter-page.png')
const encrypted = resolve(SAMPLES, '../corpus/files/irs-fw9-password.pdf')

const { browser, page, logs } = await launch({ init: () => {
  localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false } }))
} })

/** Read the stored preview metadata without loading the pictures into Node. */
const stored = () =>
  page.evaluate(
    () =>
      new Promise((res, rej) => {
        const q = indexedDB.open('writan-previews', 1)
        q.onupgradeneeded = () => q.result.createObjectStore('previews', { keyPath: 'path' })
        q.onerror = () => rej(q.error)
        q.onsuccess = () => {
          const r = q.result.transaction('previews').objectStore('previews').getAll()
          r.onsuccess = () => {
            q.result.close()
            res(Object.fromEntries(r.result.map((p) => [p.path, { type: p.type, size: p.bytes.byteLength, width: p.width, at: p.at, stamp: p.stamp }])))
          }
        }
      }),
  )
async function until(test, what, timeout = 15000) {
  const end = Date.now() + timeout
  for (;;) {
    const s = await stored()
    if (test(s)) return s
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}: ${JSON.stringify(s)}`)
    await page.waitForTimeout(250)
  }
}

try {
  await start(page)
  await open(page, md)
  await page.locator('.view[data-active=true] .cm-content').waitFor({ state: 'attached' })
  await open(page, docx)
  await page.waitForFunction(() => !!window.__docxEditor, null, { timeout: 15000 })

  const first = await until((s) => s[md] && s[docx], 'both previews')
  check('a preview is drawn for each open file', !!first[md] && !!first[docx])

  await open(page, image)
  await page.locator('.img-picture').waitFor()
  await page.evaluate(() => window.__workspace.useWorkspace.getState().activate('home'))
  check('Home shows the whole portrait image', await page.locator('.rt-picture img').evaluate(async (img) => {
    await img.decode()
    return img.naturalHeight > img.naturalWidth && img.height <= img.closest('.recent-thumb').clientHeight
  }))

  // Cleared with the rest of the history (Settings › General and the command palette).
  await open(page, docx)
  await until((s) => !!s[docx], 'a new preview')
  await page.evaluate(() => window.__workspace.useWorkspace.getState().clearRecents())
  await until((s) => Object.keys(s).length === 0, 'the store to empty')
  check('clearing recent files removes every preview', Object.keys(await stored()).length === 0)

  // Looked at for a moment and closed, on a dark page and then on a white one.
  const look = async (theme) => {
    await page.evaluate((theme) => window.__workspace.useWorkspace.setState({ theme, themeMode: theme }), theme)
    await open(page, pptx)
    await page.waitForFunction(() => {
      const w = window.__workspace
      return !!w.getEditor(w.useWorkspace.getState().activeId)?.preview
    })
    await page.waitForTimeout(1000)
    await page.evaluate(async () => {
      const ws = window.__workspace.useWorkspace.getState()
      await ws.closeTab()
      ws.activate('home')
    })
    return corner(theme === 'dark')
  }
  /** Waits until the card's picture is as dark or light as asked, and says whether it got there. */
  const corner = (dark) =>
    page
      .waitForFunction(
        async (dark) => {
          const img = document.querySelector('.rt-shot-slide img')
          if (!img) return false
          // One that's being replaced can't be decoded.
          if (!(await img.decode().then(() => true, () => false))) return false
          const canvas = document.createElement('canvas')
          const ctx = canvas.getContext('2d')
          ctx.drawImage(img, 0, 0)
          return ctx.getImageData(10, 10, 1, 1).data[0] < 128 === dark
        },
        dark,
        { timeout: 5000 },
      )
      .then(() => true, (err) => (console.log(err.message), false))
  check('a file closed a second after it opened has a preview, dark on dark pages', await look('dark'))
  check('and a light one in light mode', await look('light'))
  await page.evaluate(() => window.__workspace.useWorkspace.setState({ theme: 'dark', themeMode: 'dark' }))
  check('Home goes back to the dark one without opening the file', await corner(true))
  await page.evaluate(() => window.__workspace.useWorkspace.setState({ theme: 'light', themeMode: 'light' }))

  await open(page, encrypted)
  await page.getByPlaceholder('Password', { exact: true }).fill('corpus')
  await page.getByRole('button', { name: 'Unlock' }).click()
  await page.locator('.center-state .dialog').waitFor({ state: 'detached' })
  check('an unlocked PDF cannot produce a thumbnail', await page.evaluate(async () => {
    const w = window.__workspace
    return (await w.getEditor(w.useWorkspace.getState().activeId).preview()) === null
  }))

  await page.evaluate((path) => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.closeTab(ws.tabs.find((t) => t.path === path).id)
  }, md)
  await open(page, md)
  const saved = (await until((s) => s[md], 'the saved Markdown preview'))[md]
  await page.evaluate(() => {
    const w = window.__workspace
    w.getEditor(w.useWorkspace.getState().activeId).viewMode('write')
  })
  await page.locator('.view[data-active=true] .cm-content').click()
  await page.keyboard.insertText('Discard this preview text')
  await page.waitForFunction(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.tabs.find((t) => t.id === ws.activeId)?.dirty
  })
  // Give the old edit-triggered capture time to run before discarding.
  await page.waitForTimeout(4000)
  await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
  await page.getByRole('button', { name: 'Don’t save' }).click()
  await page.waitForFunction((path) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === path), md)
  check('discarding edits keeps the saved thumbnail', (await stored())[md]?.at === saved.at)
  check('the unlocked PDF stays out of the preview cache', !(await stored())[encrypted])
} catch (err) {
  check('home previews', false, err.message)
} finally {
  await done(browser, logs)
}
