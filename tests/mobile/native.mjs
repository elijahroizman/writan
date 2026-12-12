// Exercise the packaged canvas through the same message boundary as the iPhone app.
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { resolve, sep } from 'node:path'
import { webkit } from 'playwright'

const root = resolve('dist-mobile')
const browser = await webkit.launch()
try {
  const page = await browser.newPage({ viewport: { width: 430, height: 770 }, hasTouch: true, isMobile: true })
  const messages = []
  const files = new Map([['Library Update.docx', await readFile('scripts/tour/Library Update.docx', 'base64')]])
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.setDefaultTimeout(8000)
  await page.route('**/*', (route) => {
    const url = new URL(route.request().url())
    if (url.protocol === 'blob:') return route.continue()
    const file = resolve(root, '.' + (url.pathname === '/' ? '/index.html' : decodeURIComponent(url.pathname)))
    if (url.origin !== 'http://localhost' || !file.startsWith(root + sep)) return route.abort()
    return route.fulfill({ path: file })
  })
  await page.exposeFunction('sendToShell', (data) => {
    messages.push(data)
    switch (data.event) {
      case 'list':
        return Array.from(files.keys(), (name) => 'local:/' + name)
      case 'read':
        return files.get(data.name)
      case 'exists':
        return files.has(data.name) ? 'yes' : 'no'
      case 'write':
        files.set(data.name, data.data)
        break
      case 'check':
        return { words: [] }
      case 'error':
        errors.push(data.message)
    }
  })
  await page.addInitScript(() => {
    window.webkit = { messageHandlers: { writan: { postMessage: window.sendToShell } } }
  })
  const last = (event) => messages.findLast((m) => m.event === event)
  async function send(action, value) {
    await page.evaluate((cmd) => window.writan(cmd), { action, value, id: last('state')?.active ?? 'home' })
  }
  async function waitFor(predicate, name) {
    for (let i = 0; i < 160; i++) {
      if (errors.length) throw Error(errors.join('\n'))
      if (predicate()) return
      await page.waitForTimeout(50)
    }
    throw Error(name + ' timed out ' + JSON.stringify([last('state'), last('tools')]))
  }
  const tool = async (label) => {
    const find = () => [...last('tools').tools, ...last('tools').sheets].find((t) => t.label === label)
    await waitFor(find, label)
    await send('tool', find().id)
  }
  await page.goto('http://localhost/')
  await waitFor(() => last('ready'), 'Ready')
  assert.equal(await page.locator('.m-dock,.m-head').count(), 0)
  await send('open', ['local:/Library Update.docx'])
  await page.locator('.docx-page-content span').filter({ hasText: 'Harbour' }).first().waitFor()
  await tool('Edit')
  await waitFor(() => last('state').typing, 'Typing')
  await page.keyboard.type('Hello Writan ')
  await send('word', ['open'])
  await waitFor(() => last('wordState'), 'Word formatting')
  const previous = last('wordState')
  assert.ok(previous.styles.length && previous.fonts.length)
  assert.equal(typeof previous.selection, 'boolean')
  assert.equal(typeof previous.size, 'number')
  assert.ok(previous.margins.top >= 0)
  await send('word', ['size', '30'])
  await waitFor(() => last('wordState').size === 30, 'Set size')
  await send('word', ['size', String(previous.size)])
  await send('word', ['resume'])
  await tool('Format')
  await waitFor(() => last('state').covered, 'Format')
  await page.getByRole('button', { name: 'Apply', exact: true }).click()
  await waitFor(() => last('state').typing && !last('state').covered, 'Resume')
  await tool('Insert')
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await send('save')
  await waitFor(() => messages.some((m) => m.event === 'write'), 'Save')
  await send('close', last('state').active)
  await waitFor(() => last('state').active === 'home', 'Close')
  await send('open', ['local:/Library Update.docx'])
  await page.locator('.docx-page-content').filter({ hasText: 'Hello Writan' }).first().waitFor()
  for (const [kind, label] of [
    ['xlsx', 'New sheet'],
    ['pptx', 'Speaker notes'],
    ['md', 'Source'],
    ['txt', 'Done'],
  ]) {
    await send('home')
    await waitFor(() => last('state').active === 'home', 'Home')
    await send('new', kind)
    await tool(label)
    if (kind === 'xlsx') await waitFor(() => last('tools').sheets.length === 3, 'Sheet switcher')
    if (kind === 'pptx') await page.locator('.notes-pane').waitFor()
    if (kind === 'md') {
      await send('keyboard', true)
      await tool('#')
      await send('keyboard', false)
      await waitFor(() => !last('tools').tools.some((t) => t.label === '#'), 'Hide Markdown')
    }
  }
  assert.deepEqual(errors, [])
  console.log('Native canvas commands, DOCX edit and round trip, keyboard, worksheets, notes, Markdown and text passed.')
} finally {
  await browser.close()
}
