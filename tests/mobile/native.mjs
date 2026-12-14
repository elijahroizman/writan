// Exercise the packaged canvas through the same message boundary as the iPhone app.
import { runInNewContext } from 'node:vm'
import { attachShell } from './shell.mjs'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { webkit } from 'playwright'

const root = resolve('dist-mobile')
const browser = await webkit.launch()
try {
  const page = await browser.newPage({ viewport: { width: 430, height: 770 }, hasTouch: true, isMobile: true })
  const shell = await attachShell(page, root)
  const { messages, files, errors, hash, last, send, waitFor, tool } = shell
  await page.goto('http://localhost/')
  await waitFor(() => last('ready'), 'Ready')
  assert.equal(await page.locator('.m-dock,.m-head').count(), 0)
  const parser = runInNewContext((await readFile(resolve(root, 'theme-reader.js'), 'utf8')) + ';WritanThemes')
  const json = JSON.stringify({ name: 'Sea', accent: '#174565', light: '#deebff', dark: '#122347' })
  const draft = { ...parser.parseThemeFile(json), id: 'custom-sea', custom: true }
  const choices = JSON.parse(await readFile(resolve(root, 'palettes.json'), 'utf8'))
  assert.deepEqual(choices, JSON.parse(JSON.stringify(last('settings').colors.choices)))
  // Keep autosave off while exercising manual save and conflict handling. Otherwise the
  // 3 s autosave timer can write Library Update.docx and clear dirty before the conflict check.
  const prefs = { name: '', detect: true, autosave: false, theme: 'dark', colors: { choices: [...choices, draft], selected: draft.id, realPages: true } }
  await send('preferences', prefs)
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).dark), draft.id)
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.settings')).autosave.enabled), false)
  await send('preferences', { ...prefs, colors: { ...prefs.colors, darkSelection: 'clay' } })
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).dark), 'clay')
  const original = files.get('Library Update.docx')
  await send('open', ['local:/Library Update.docx'])
  await page.locator('.docx-page-content span').filter({ hasText: 'Harbour' }).first().waitFor()
  await tool('Edit')
  await waitFor(() => last('state').typing, 'Typing')
  // Typed text goes straight to the engine and never through the hidden field. On iPhone,
  // clearing the field after each key dropped most keys typed quickly.
  await page.evaluate(() => {
    const field = document.activeElement
    if (!field?.matches('.wp-input')) throw Error('The Word editor does not have focus')
    window.fieldChanges = 0
    field.addEventListener('input', () => window.fieldChanges++)
  })
  await page.keyboard.type('Hello Writan ')
  assert.equal(await page.evaluate(() => window.fieldChanges), 0, 'Typed text must not pass through the hidden field')
  await waitFor(() => last('state').tabs.find((t) => t.id === last('state').active)?.dirty, 'Dirty after typing')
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
  assert.equal(messages.filter((m) => m.event === 'write').length, 0, 'Autosave is off, so nothing should write before Save')
  assert.equal(files.get('Library Update.docx'), original)
  const replacement = Buffer.from('a newer version in Files').toString('base64')
  files.set('Library Update.docx', replacement)
  await send('save')
  assert.match(last('ask').title, /changed/i)
  assert.equal(await page.locator('.dialog').count(), 0, 'Questions are system alerts, not the desktop box')
  assert.equal(files.get('Library Update.docx'), replacement)
  assert.ok(last('state').tabs.find((t) => t.id === last('state').active).dirty)
  files.set('Library Update.docx', original)
  const readsBeforeSave = shell.reads
  const writesBeforeSave = messages.filter((m) => m.event === 'write').length
  await send('save')
  await waitFor(() => messages.filter((m) => m.event === 'write').length > writesBeforeSave, 'Save')
  assert.equal(last('write').expectedSha256, hash(original))
  assert.equal(shell.reads, readsBeforeSave, 'Saving should not send the existing document back into the canvas')
  await waitFor(() => !last('state').tabs.find((t) => t.id === last('state').active)?.dirty, 'Clean after save')
  await waitFor(() => last('preview')?.stamp === hash(files.get('Library Update.docx')), 'Preview after save')
  assert.equal(last('preview').name, 'Library Update.docx')
  assert.ok(last('preview').data.startsWith('/9j/') && last('preview').data.length < 175000)
  assert.equal(shell.reads, readsBeforeSave, 'Preview must reuse the mounted editor')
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
  assert.equal(last('settings').autosave, false)
  await send('preferences', { ...prefs, autosave: true, theme: 'light', colors: { choices, selected: 'workspace', realPages: false } })
  assert.equal(last('settings').colors.darkSelection, 'clay')
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.appearance')).light), 'workspace')
  assert.equal(await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.settings')).autosave.enabled), true)
  const recovered = last('state').tabs.find((t) => t.kind === 'docx' && !t.path && t.dirty)
  assert.ok(recovered, 'Restore unsaved tab')
  await send('activate', recovered.id)
  await page.locator('.docx-page-content').filter({ hasText: 'Recovered words' }).first().waitFor()
  // Closing unsaved work asks through a system action sheet, over the host's own header.
  messages.length = 0
  await send('close', recovered.id)
  const question = last('ask')
  assert.match(question.title, /save the changes you made/)
  assert.deepEqual(
    question.buttons.map((b) => [b.label, !!b.danger]),
    [['Don’t Save', true], ['Cancel', false], ['Save', false]],
  )
  assert.equal(question.cancel, 'cancel')
  const states = messages.filter((m) => m.event === 'state')
  assert.ok(states.every((m) => m.tabs.some((t) => t.id === recovered.id)), 'Cancel keeps the document open')
  assert.ok(states.every((m) => !m.covered), 'A system alert leaves the header in place')
  shell.answers.push('discard')
  await send('close', recovered.id)
  await waitFor(() => !last('state').tabs.some((t) => t.id === recovered.id), 'Don’t Save closes')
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
