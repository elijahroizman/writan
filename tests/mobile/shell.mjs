// Stand in for the Swift host. All edits stay in memory while the packaged app runs.
import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { resolve, sep } from 'node:path'
import assert from 'node:assert/strict'

export async function attachShell(page, root) {
  const messages = []
  const files = new Map([['Library Update.docx', await readFile('scripts/tour/Library Update.docx', 'base64')]])
  files.set('Photo.png', await readFile('src-tauri/icons/128x128.png', 'base64'))
  const writes = new Map()
  // What the next system alerts answer. Without one, an alert is cancelled.
  const answers = []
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
    if (!root) return route.continue()
    const file = resolve(root, '.' + (url.pathname === '/' ? '/index.html' : decodeURIComponent(url.pathname)))
    if (url.origin !== 'http://localhost' || !file.startsWith(root + sep)) return route.abort()
    return route.fulfill({ path: file })
  })
  await page.exposeFunction('sendToShell', (data) => {
    messages.push(data)
    switch (data.event) {
      case 'previewVersion':
        return files.has(data.name) ? hash(files.get(data.name)) : ''
      case 'list':
        return Array.from(files.keys(), (name) => 'local:/' + name)
      case 'exists':
        return files.has(data.name) ? 'yes' : 'no'
      // Older TestFlight builds used a single base64 message for reads and writes.
      case 'read':
        reads++
        return files.get(data.name)
      case 'write':
        assert.ok(data.data.length <= 1024 * 1024)
        writes.set(data.transfer, (writes.get(data.transfer) ?? '') + data.data)
        if (data.last !== false) {
          const updated = writes.get(data.transfer)
          writes.delete(data.transfer)
          if (data.expectedSha256 && data.expectedSha256 !== hash(files.get(data.name))) throw Error('__WRITAN_CONFLICT__')
          files.set(data.name, updated)
          return hash(updated)
        }
        break
      case 'ask':
        return answers.shift() ?? data.cancel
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
  return { messages, files, errors, answers, hash, last, send, waitFor, tool, get reads() { return reads } }
}
