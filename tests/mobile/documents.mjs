// Exercise actual files in the packaged iOS canvas through the Swift message boundary.
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { webkit } from 'playwright'
import { attachShell } from './shell.mjs'

const browser = await webkit.launch()
try {
  const page = await browser.newPage({ viewport: { width: 390, height: 700 }, hasTouch: true, isMobile: true })
  const shell = await attachShell(page, resolve('dist-mobile'))
  const { files, messages, errors, last, send, waitFor, hash } = shell
  files.set('Lease.pdf', await readFile('scripts/tour/Lease.pdf', 'base64'))
  files.set('Spring Launch.pptx', await readFile('scripts/tour/Spring Launch.pptx', 'base64'))
  files.set('Budget.xlsx', await readFile('crates/office-sheets/tests/poi-simple-monthly-budget.xlsx', 'base64'))
  files.set('Readings.csv', Buffer.from('Day,Height\nMonday,5\nTuesday,6\n').toString('base64'))
  files.set('Plan #1 – café.md', Buffer.from('# Field notes\n\n- [ ] Pack a camera').toString('base64'))
  // Cross a bridge message boundary in the middle of a multibyte character.
  const chunkBytes = 768 * 1024
  const line = 'x'.repeat(63) + '\n'
  const journal = Buffer.from(line.repeat(chunkBytes / line.length).slice(0, -1) + '🌊\n')
  files.set('Journal.txt', journal.toString('base64'))

  await page.goto('http://localhost/')
  await waitFor(() => last('ready'), 'Canvas ready')
  assert.equal(shell.reads, 0, 'Starting on Home must not read the library')
  for (const [name, data] of [...files]) {
    if (name === 'Photo.png') continue // Photos use native ImageIO. native.mjs tests their editor.
    const path = 'local:/' + name
    const reads = shell.reads
    await send('open', [path])
    await waitFor(() => last('preview')?.name === name, name + ' first preview')
    const state = last('state')
    assert.equal(state.tabs.find((tab) => tab.id === state.active)?.path, path)
    assert.equal(last('preview').stamp, hash(data))
    const jpeg = Buffer.from(last('preview').data, 'base64')
    assert.ok(jpeg.length <= 128 * 1024, name + ' exceeds the native preview budget')
    assert.ok(await page.evaluate(async (base64) => {
      const image = new Image()
      image.src = 'data:image/jpeg;base64,' + base64
      await image.decode()
      return image.naturalWidth > 0 && image.naturalWidth <= 320 && image.naturalHeight > 0
    }, last('preview').data), name + ' must produce a decodable thumbnail')
    await send('home')
    await waitFor(() => last('state').active === 'home', 'Return to Home')
    await send('open', [path])
    await waitFor(() => last('state').active === state.active, 'Reuse the existing tab')
    assert.equal(last('state').tabs.length, 1)
    assert.equal(shell.reads, reads + 1, name + ' must not be reread for previews or tab activation')

    if (name === 'Journal.txt') {
      await send('export', false)
      const chunks = messages.filter((m) => m.event === 'share')
      assert.ok(chunks.length > 1)
      const parts = chunks.map((chunk, i) => {
        assert.equal(chunk.name, name)
        assert.equal(chunk.transfer, chunks[0].transfer)
        assert.equal(chunk.last, i === chunks.length - 1)
        assert.ok(chunk.data.length <= 1024 * 1024)
        return Buffer.from(chunk.data, 'base64')
      })
      assert.equal(Buffer.compare(Buffer.concat(parts), journal), 0, 'Sharing must preserve every byte')
      await send('saveAs', name)
      await waitFor(() => files.has('Journal 2.txt'), 'Save a copy without overwriting the source')
      assert.equal(hash(files.get('Journal 2.txt')), hash(data))
      assert.equal(hash(files.get(name)), hash(data))
      await waitFor(() => last('state').tabs.find((tab) => tab.id === last('state').active)?.path === 'local:/Journal 2.txt', 'Copy is active')
    }
    await send('close', state.active)
    await waitFor(() => last('state').tabs.length === 0, 'Close ' + name)
  }
  assert.deepEqual(errors, [])
  console.log('iOS document previews, tab reuse, chunked sharing and duplicate names passed')
} finally {
  await browser.close()
}
