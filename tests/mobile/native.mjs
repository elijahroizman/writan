// Exercise the packaged canvas through the same message boundary as the iPhone app.
import { runInNewContext } from 'node:vm'
import { createHash } from 'node:crypto'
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
  files.set('Photo.png', await readFile('src-tauri/icons/128x128.png', 'base64'))
  const writes = new Map()
  const hash = (base64) => createHash('sha256').update(base64, 'base64').digest('hex')
  let reads = 0
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.setDefaultTimeout(8000)
  await page.route('**/*', (route) => {
    const url = new URL(route.request().url())
    if (url.protocol === 'blob:') return route.continue()
    if (url.pathname.startsWith('/document/')) {
      reads++
      const data = files.get(decodeURIComponent(url.pathname.slice(10)))
      return data ? route.fulfill({ body: Buffer.from(data, 'base64') }) : route.abort()
    }
    const file = resolve(root, '.' + (url.pathname === '/' ? '/index.html' : decodeURIComponent(url.pathname)))
    if (url.origin !== 'http://localhost' || !file.startsWith(root + sep)) return route.abort()
    return route.fulfill({ path: file })
  })
  await page.exposeFunction('sendToShell', (data) => {
    messages.push(data)
    switch (data.event) {
      case 'list':
        return Array.from(files.keys(), (name) => 'local:/' + name)
      case 'exists':
        return files.has(data.name) ? 'yes' : 'no'
      case 'write':
        assert.ok(data.data.length <= 1024 * 1024)
        writes.set(data.transfer, (writes.get(data.transfer) ?? '') + data.data)
        if (data.last) {
          const updated = writes.get(data.transfer)
          writes.delete(data.transfer)
          if (data.expectedSha256 && data.expectedSha256 !== hash(files.get(data.name))) throw Error('__WRITAN_CONFLICT__')
          files.set(data.name, updated)
          return hash(updated)
        }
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
    const find = () =>
      last('tools')?.id === last('state')?.active &&
      [...last('tools').tools, ...last('tools').sheets].find((t) => t.label === label && !t.disabled)
    await waitFor(find, label)
    await send('tool', find().id)
  }
  await page.goto('http://localhost/')
  await waitFor(() => last('ready'), 'Ready')
  assert.equal(await page.locator('.m-dock,.m-head').count(), 0)
  const parser = runInNewContext((await readFile(resolve(root, 'theme-reader.js'), 'utf8')) + ';WritanThemes')
  const json = JSON.stringify({ name: 'Sea', accent: '#174565', light: '#deebff', dark: '#122347' })
  const draft = { ...parser.parseThemeFile(json), id: 'custom-sea', custom: true }
  const choices = JSON.parse(await readFile(resolve(root, 'palettes.json'), 'utf8'))
  assert.deepEqual(choices, JSON.parse(JSON.stringify(last('settings').colors.choices)))
  const prefs = { name: '', detect: true, autosave: true, theme: 'dark', colors: { choices: [...choices,draft], selected: draft.id, realPages: true } }
  await send('preferences', prefs)
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).dark), draft.id)
  await send('preferences', { ...prefs, colors: { ...prefs.colors, darkSelection: 'clay' } })
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).dark), 'clay')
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
  const original = files.get('Library Update.docx')
  const readsBeforeSave = reads
  await send('save')
  await waitFor(() => messages.some((m) => m.event === 'write'), 'Save')
  assert.equal(last('write').expectedSha256, hash(original))
  assert.equal(reads, readsBeforeSave, 'Saving should not send the existing document back into the canvas')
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
    if (kind === 'xlsx') {
      await waitFor(() => last('tools').sheets.length === 3, 'Sheet switcher')
      await page.getByRole('button', { name: 'Edit cell' }).click()
      await page.keyboard.type('discard me')
      await page.getByRole('button', { name: 'Cancel edit' }).click()
      assert.equal(await page.getByLabel('Cell contents').inputValue(), '')
    }
    if (kind === 'pptx') {
      await page.locator('.notes-pane').waitFor()
      await tool('Present')
      await waitFor(() => last('state').covered, 'Hide presentation chrome')
      await page.setViewportSize({ width: 832, height: 420 })
      await page.getByRole('button', { name: 'Next slide' }).click()
      await page.locator('.m-present-top strong').filter({ hasText: '2 / 2' }).waitFor()
      await page.getByRole('button', { name: 'Exit presentation' }).click()
      await page.setViewportSize({ width: 430, height: 770 })
      await waitFor(() => !last('state').covered, 'Return from presentation')
    }
    if (kind === 'md') {
      await send('keyboard', true)
      await tool('#')
      await send('keyboard', false)
      await waitFor(() => !last('tools').tools.some((t) => t.label === '#'), 'Hide Markdown')
    }
  }
  await send('open', ['local:/Photo.png'])
  await tool('Draw')
  await waitFor(() => last('tools').tools.some((t) => t.color), 'Show image colours')
  await tool('Pan')
  await waitFor(() => last('tools').tools.every((t) => !t.color), 'Hide image colours')
  await send('new', 'docx')
  await waitFor(() => last('state').tabs.at(-1)?.kind === 'docx', 'Untitled document')
  await tool('Edit')
  await waitFor(() => last('state').typing, 'Editing unsaved file')
  await page.keyboard.type('Recovered words')
  await send('flush')
  await waitFor(() => last('flushed'), 'Checkpoint')
  messages.length = 0
  await page.reload()
  await waitFor(() => last('ready'), 'Reload')
  assert.equal(last('settings').colors.selected, draft.id)
  await send('preferences', { ...prefs, theme: 'light', colors: {choices, selected: 'workspace', realPages: false} })
  assert.equal(last('settings').colors.darkSelection, 'clay')
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).light), 'workspace')
  const recovered = last('state').tabs.find((t) => t.kind === 'docx' && !t.path && t.dirty)
  assert.ok(recovered, 'Restore unsaved tab')
  await send('activate', recovered.id)
  await page.locator('.docx-page-content').filter({ hasText: 'Recovered words' }).first().waitFor()
  // A blocked recovery store must not strand Home. An old Swift tab identifier
  // must fail cleanly without changing the active tab or swallowing the next open.
  await page.addInitScript(() => {
    indexedDB.open = () => ({})
  })
  messages.length = 0
  await page.reload()
  await waitFor(() => last('ready'), 'Startup with unresponsive recovery storage')
  await send('activate', 'missing-tab')
  await waitFor(() => last('openFailed'), 'Missing tab signal')
  assert.equal(last('state').active, 'home')
  await send('open', ['local:/Library Update.docx'])
  await page.locator('.docx-page-content').filter({ hasText: 'Hello Writan' }).first().waitFor()
  assert.deepEqual(errors, [])
  console.log('Native canvas commands, DOCX edit and round trip, keyboard, worksheets, notes, Markdown and text passed.')
} finally {
  await browser.close()
}
