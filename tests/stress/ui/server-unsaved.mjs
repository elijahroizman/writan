// Unsaved edits to files on a server (docs/internals/servers.md, src/lib/recovery.ts): nothing of
// the file itself is stored on this computer, and the edits come back after a crash, whether the
// server can be reached, can't be, or no longer has the version they were made on. The server is
// faked here, outside the page, so it outlasts a reload. Its deltas are simpler than the app's,
// which src-tauri/src/remote/delta.rs tests.
import { createCipheriv, createDecipheriv, createHash, randomBytes } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { join, resolve } from 'node:path'
import { deflateRawSync } from 'node:zlib'
import JSZip from 'jszip'
import { commentsPdf } from '../gen/comments-pdf.mjs'
import { launch, start, check, done, shot, signedPdf } from './harness.mjs'

const ID = 's123456789'
const at = (path) => `remote:${ID}:${path}`
const MD = '/home/eli/notes.md'
const OTHER = '/home/eli/other.md'
const DOCX = '/home/eli/report.docx'
const CSV = '/home/eli/people.csv'
const PDF = '/home/eli/paper.pdf'
const HERE = fileURLToPath(new URL('../../../scripts/tour/Library Update.docx', import.meta.url))
const LOCAL = fileURLToPath(new URL('../README.md', import.meta.url))
const MARKER = 'ZEBRA-QUARTZ-1187'
const sha = (bytes) => createHash('sha256').update(bytes).digest('hex')
const lines = (n) => Array.from({ length: n }, (_, i) => `Paragraph ${i} of the file on the server${i === Math.floor(n * 0.7) ? ` ${MARKER}` : ''}.`)

const markdown = Buffer.from(lines(300).join('\n\n') + '\n')
// Quoted where Writan wouldn't, so saving it changes every line.
const csv = Buffer.from('id,name\r\n' + lines(300).map((t, i) => `${i},"${t}"`).join('\r\n') + '\r\n')
const docx = await (async () => {
  const zip = await JSZip.loadAsync(readFileSync(resolve(import.meta.dirname, '../../../scripts/tour/Library Update.docx')))
  const xml = await zip.file('word/document.xml').async('string')
  const end = xml.includes('<w:sectPr') ? xml.lastIndexOf('<w:sectPr') : xml.indexOf('</w:body>')
  const added = lines(200).map((t) => `<w:p><w:r><w:t>${t}</w:t></w:r></w:p>`).join('')
  zip.file('word/document.xml', xml.slice(0, end) + added + xml.slice(end))
  return zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
})()

// ── The server

const server = {
  online: true,
  files: new Map(),
  /** Versions it still has, by digest: those held. The files as they are now it has anyway. */
  versions: new Map(),
  holds: new Set(),
  log: [],
  /** Requests that wait: command → a promise, or null to go ahead. */
  gate: {},
  arrived: {},
}
/** This computer's folder of keys. It outlasts the page as well. */
const laptop = { keys: new Map(), readOnly: false, stuck: 0 }
/** Everything a test types, and what's in the files. None of it may be written to the page's storage in the clear. */
const CLEAR = String.raw`(FIRST|SECOND|THIRD|NEWER|CSV|AWAY|EARLY|LOST|CLOSE|QUIT|AUTO|DUP|KEY)EDIT|INCOPY|INCONVERTED|MORE |${MARKER}|Paragraph \d+ of`
const written = []
const has = (path, digest) => (sha(server.files.get(path) ?? '') === digest ? server.files.get(path) : server.versions.get(digest))
function put(path, bytes) {
  const old = server.files.get(path)
  if (old && server.holds.has(`${path} ${sha(old)}`)) server.versions.set(sha(old), old)
  server.files.set(path, bytes)
}

/** Where the new bytes are in the old ones, by blocks of 16. What isn't stays readable, so a search finds it. */
function pieces(base, next) {
  const [a, b] = [base.toString('latin1'), next.toString('latin1')]
  const blocks = new Map()
  for (let i = 0; i + 16 <= a.length; i += 16) if (!blocks.has(a.slice(i, i + 16))) blocks.set(a.slice(i, i + 16), i)
  const out = []
  let fresh = 0
  for (let i = 0; i < b.length; ) {
    const from = blocks.get(b.slice(i, i + 16))
    if (from === undefined) {
      i++
      continue
    }
    let len = 16
    while (i + len < b.length && a[from + len] === b[i + len]) len++
    if (i > fresh) out.push(b.slice(fresh, i))
    out.push([from, len])
    fresh = i += len
  }
  if (fresh < b.length) out.push(b.slice(fresh))
  return out
}
const patch = (base, list) => Buffer.concat(list.map((p) => (typeof p === 'string' ? Buffer.from(p, 'latin1') : base.subarray(p[0], p[0] + p[1]))))
const isZip = (b) => b.subarray(0, 2).toString() === 'PK'
async function diff(base, next) {
  if (!isZip(next)) return Buffer.from(JSON.stringify({ file: pieces(base, next) }))
  const [a, b] = await Promise.all([JSZip.loadAsync(base), JSZip.loadAsync(next)])
  const parts = {}
  for (const name of Object.keys(b.files)) {
    const old = (await a.file(name)?.async('nodebuffer')) ?? Buffer.alloc(0)
    parts[name] = pieces(old, await b.files[name].async('nodebuffer'))
  }
  return Buffer.from(JSON.stringify({ parts }))
}
async function apply(base, delta) {
  const d = JSON.parse(delta.toString())
  if (!d.parts) return patch(base, d.file)
  const [a, out] = [await JSZip.loadAsync(base), new JSZip()]
  for (const [name, s] of Object.entries(d.parts)) out.file(name, patch((await a.file(name)?.async('nodebuffer')) ?? Buffer.alloc(0), s))
  return out.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
}

/** The versions the app has hashes of. A crash forgets them. */
let hashed = new Map()
const offline = () => {
  if (!server.online) throw '__WRITAN_OFFLINE__ ssh: connect to host bbb port 22: No route to host'
}
async function answer(cmd, { path, sha256, body, expected, id, ids }) {
  server.log.push(sha256 ? `${cmd} ${sha256.slice(0, 6)}` : cmd)
  const bytes = body === undefined ? null : Buffer.from(body, 'base64')
  const file = path?.replace(`remote:${ID}:`, '')
  const passes = async () => {
    server.arrived[cmd]?.()
    await server.gate[cmd]
    offline()
  }
  const base = () => {
    const found = has(file, sha256)
    if (!found) throw '__WRITAN_GONE__'
    hashed.set(sha256, found)
    return found
  }
  const waits = async () => {
    server.arrived[cmd]?.()
    await server.gate[cmd]
  }
  switch (cmd) {
    case 'unsaved_key_new': {
      if (laptop.readOnly) throw 'Read-only file system'
      const [name, key] = [randomBytes(16).toString('hex'), randomBytes(32)]
      laptop.keys.set(name, key)
      await waits()
      return Buffer.concat([Buffer.from(name), key])
    }
    case 'unsaved_key':
      if (!laptop.keys.has(id)) throw 'The key to your unsaved edits is missing.'
      return laptop.keys.get(id)
    case 'unsaved_key_delete':
      await waits()
      if (laptop.stuck-- > 0) throw 'The file is in use'
      laptop.keys.delete(id)
      return null
    case 'unsaved_keys_keep':
      for (const name of [...laptop.keys.keys()]) if (!ids.includes(name)) laptop.keys.delete(name)
      return null
    case 'read_file':
      await passes()
      if (!server.files.has(file)) throw 'No such file'
      hashed.set(sha(server.files.get(file)), server.files.get(file))
      return server.files.get(file)
    case 'path_info':
      await passes()
      return { exists: server.files.has(file), isDir: false, size: 1, modifiedMs: 1 }
    case 'write_file': {
      offline()
      const now = server.files.get(file)
      if (expected && now && sha(now) !== expected) throw `__WRITAN_CONFLICT__:${sha(now)}`
      put(file, bytes)
      hashed.set(sha(bytes), bytes)
      // It's saved, and the answer may still get lost.
      await passes()
      return sha(bytes)
    }
    case 'unsaved_hold':
      await passes()
      if (!has(file, sha256)) return false
      server.holds.add(`${file} ${sha256}`)
      return true
    case 'unsaved_release':
      await passes()
      server.holds.delete(`${file} ${sha256}`)
      server.versions.delete(sha256)
      return null
    case 'unsaved_base':
      await passes()
      return base()
    case 'unsaved_diff': {
      server.arrived[cmd]?.()
      await server.gate[cmd]
      if (!hashed.has(sha256)) offline()
      return diff(hashed.get(sha256) ?? base(), bytes)
    }
    case 'unsaved_apply':
      await passes()
      return apply(base(), bytes)
  }
}

const { browser, context, page, logs } = await launch({
  init: ({ id, clear }) => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: sessionStorage.getItem('autosave') === '1', delay: 1, kinds: {} } }))
    // Every write, as it's made: a row that's encrypted a moment later would be too late.
    const find = new RegExp(clear)
    const put = IDBObjectStore.prototype.put
    IDBObjectStore.prototype.put = function (row, ...rest) {
      for (const [k, v] of Object.entries(row)) {
        const text = v instanceof Uint8Array ? new TextDecoder('latin1').decode(v) : typeof v === 'string' ? v : ''
        // A file from here is stored as it is, for as long as it is one from here.
        const tab = window.__workspace?.useWorkspace.getState().tabs.find((t) => t.id === (row.docId ?? row.id))
        if (find.test(text) && (!tab || tab.path?.startsWith('remote:'))) void window.__server('written', { store: this.name, field: k, text: text.match(find)[0] })
      }
      if (this.name === 'docs') (window.__rows ??= []).push({ base: row.base, path: row.path })
      return put.call(this, row, ...rest)
    }
    if (sessionStorage.getItem('noOps')) {
      const all = IDBObjectStore.prototype.getAll
      IDBObjectStore.prototype.getAll = function (...args) {
        if (this.name === 'ops' && !window.__readable) throw new Error('The log can’t be read.')
        return all.apply(this, args)
      }
    }
    if (sessionStorage.getItem('noRecovery')) {
      const open = IDBFactory.prototype.open
      IDBFactory.prototype.open = function (name, ...rest) {
        if (name === 'writan-recovery' && !window.__readable) throw new Error('The database can’t be opened.')
        return open.call(this, name, ...rest)
      }
    }
    if (sessionStorage.getItem('slowRecovery')) {
      const open = IDBFactory.prototype.open
      IDBFactory.prototype.open = function (name, ...rest) {
        const req = open.call(this, name, ...rest)
        if (name === 'writan-recovery') Object.defineProperty(req, 'onsuccess', { set: (fn) => req.addEventListener('success', (e) => setTimeout(() => fn.call(req, e), 1000)) })
        return req
      }
    }
    const real = window.__TAURI_INTERNALS__.invoke
    const text = (bytes) => btoa(Array.from(new Uint8Array(bytes), (b) => String.fromCharCode(b)).join(''))
    const remote = (window.__remote = { events: null, index: 0, retries: 0, quit: 0, forgot: [] })
    remote.emit = (message) => window[`_${remote.events?.id}`]?.({ message, index: remote.index++ })
    const ours = ['read_file', 'path_info', 'write_file', 'unsaved_hold', 'unsaved_release', 'unsaved_base', 'unsaved_diff', 'unsaved_apply']
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd.startsWith('unsaved_key')) {
        const reply = await window.__server(cmd, args ?? {})
        if ('error' in reply) throw reply.error
        return reply.bytes === undefined ? reply.value : Uint8Array.from(atob(reply.bytes), (c) => c.charCodeAt(0)).buffer
      }
      const headers = opts?.headers
      const path = headers?.['x-path'] ? decodeURIComponent(headers['x-path']) : args?.path
      if (ours.includes(cmd) && path?.startsWith('remote:')) {
        const reply = await window.__server(cmd, { path, sha256: args?.sha256 ?? headers?.['x-sha256'], expected: headers?.['x-expected-sha256'], body: headers ? text(args) : undefined })
        if ('error' in reply) throw reply.error
        return reply.bytes === undefined ? reply.value : Uint8Array.from(atob(reply.bytes), (c) => c.charCodeAt(0)).buffer
      }
      switch (cmd) {
        case 'write_file_supports_cas':
          return true
        case 'remote_status':
          return { name: 'laptop', allFolders: true, folders: [], machines: sessionStorage.getItem('noServers') ? [] : [{ id, name: 'bbb', kind: 'ssh' }] }
        case 'remote_folders':
          return []
        case 'remote_events':
          remote.events = args.events
          remote.emit({ type: 'state', id, state: (await window.__server('online', {})).value ? 'online' : 'offline' })
          remote.listening = true
          return null
        case 'server_retry':
          remote.retries++
          return null
        case 'unsaved_forget':
          remote.forgot.push(args.path)
          return null
        case 'quit_app':
          remote.quit++
          return null
      }
      return real(cmd, args, opts)
    }
  },
  initArg: { id: ID, clear: CLEAR },
})
await context.exposeBinding('__server', async (_, cmd, args) => {
  if (cmd === 'online') return { value: server.online }
  if (cmd === 'written') return { value: written.push(args) }
  try {
    const value = await answer(cmd, args)
    return Buffer.isBuffer(value) ? { bytes: value.toString('base64') } : { value }
  } catch (error) {
    return { error: String(error) }
  }
})

// ── What the tests do

async function reachable(online) {
  // Right after a reload nobody hears it, and what's said once someone listens may be from before.
  await page.waitForFunction(() => window.__remote?.listening)
  server.online = online
  await page.evaluate(({ id, state }) => window.__remote.emit({ type: 'state', id, state }), { id: ID, state: online ? 'online' : 'offline' })
}
/** The page goes, as in a crash: nothing gets to finish. Then `path`'s tab, if it's back, is shown. */
async function crash(path) {
  hashed = new Map()
  // The session's tab is there before recovery puts the edits in it. Not when a test holds recovery back.
  const held = await page.evaluate(() => ['noRecovery', 'noOps', 'slowRecovery'].some((k) => sessionStorage.getItem(k)))
  const kept = path && !held && (await inPage()).docs.some((d) => d.path === at(path))
  await page.reload()
  await page.waitForFunction(() => window.__workspace)
  if (!path) return
  await page.waitForFunction(({ p, kept }) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && (t.dirty || !kept)), { p: at(path), kept })
  await activate(path)
}
const tab = (path) => page.evaluate((path) => {
  const t = window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === path)
  return t && { id: t.id, dirty: t.dirty, waiting: t.waiting, deferred: !!t.deferred }
}, at(path))
const openFile = async (path) => {
  await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), at(path))
  await ready(path)
}
const ready = (path) => page.waitForFunction((path) => {
  const { useWorkspace, getEditor } = window.__workspace
  const t = useWorkspace.getState().tabs.find((t) => t.path === path)
  return t && !t.waiting && !t.deferred && getEditor(t.id)
}, at(path), { timeout: 20_000 })
const activate = (path) => page.evaluate((path) => {
  const ws = window.__workspace.useWorkspace.getState()
  ws.activate(ws.tabs.find((t) => t.path === path).id)
}, at(path))
const activateHome = () => page.evaluate(() => window.__workspace.useWorkspace.getState().activate('home'))
const typeMd = async (text) => {
  await page.evaluate(() => window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId)?.viewMode?.('write'))
  const cm = page.locator('.view[data-active="true"] .cm-content')
  await cm.waitFor()
  await cm.focus()
  await page.keyboard.press('Control+Home')
  await page.keyboard.type(text)
}
const typeDocx = async (text) => {
  await page.waitForFunction(() => window.__docxEditor, null, { timeout: 20_000 })
  await page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), text)
}
/** The document's text as its editor has it now. */
const content = async (path) => {
  const bytes = Buffer.from(await page.evaluate(async (path) => {
    const { useWorkspace, getEditor } = window.__workspace
    // Asked for each time: recovery can replace the document of a tab the session had opened.
    const editor = () => getEditor(useWorkspace.getState().tabs.find((t) => t.path === path).id)
    let b
    // Word's is there before its document is.
    for (const until = Date.now() + 15_000; !b; ) b = await (editor()?.getBytes() ?? Promise.reject(new Error('It has no editor yet.'))).catch((err) => (Date.now() > until ? Promise.reject(err) : new Promise((r) => setTimeout(r, 100))))
    return btoa(Array.from(b, (c) => String.fromCharCode(c)).join(''))
  }, at(path)), 'base64')
  return isZip(bytes) ? (await (await JSZip.loadAsync(bytes)).file('word/document.xml').async('string')).replace(/<[^>]+>/g, '') : bytes.toString()
}
/** The text in the server's copy of an Office file. */
const storedText = async (path) => {
  const zip = await JSZip.loadAsync(server.files.get(path))
  return (await Promise.all(Object.values(zip.files).filter((f) => f.name.endsWith('.xml')).map((f) => f.async('string')))).join('').replace(/<[^>]+>/g, '')
}
const times = (text, word) => text.split(word).length - 1

const latin = (s) => Buffer.from(s, 'latin1')
/** What `sealed` says, as the app encrypted it: a nonce of 12 bytes first, and a tag of 16 last. Nothing with another key. */
function unseal(key, sealed) {
  const bytes = latin(sealed)
  const d = createDecipheriv('aes-256-gcm', key, bytes.subarray(0, 12))
  d.setAuthTag(bytes.subarray(-16))
  try {
    return Buffer.concat([d.update(bytes.subarray(12, -16)), d.final()]).toString('latin1')
  } catch {
    return ''
  }
}
/** Everything the page has stored, as one string of bytes, the recovery rows, and in `edits` what those say with this computer's keys. */
async function stored() {
  const s = await inPage()
  const read = (id, sealed) => {
    const doc = s.docs.find((d) => d.id === id)
    return sealed && doc && laptop.keys.has(doc.key) ? unseal(laptop.keys.get(doc.key), sealed) : ''
  }
  const current = s.ops.filter((o) => s.docs.some((d) => d.id === o.id && d.gen === o.gen))
  const edits = [...s.docs.map((d) => read(d.id, d.sealed)), ...current.map((o) => read(o.id, o.op))].join('\n')
  return { ...s, docs: s.docs.map(({ sealed, ...d }) => ({ ...d, delta: sealed.length })), ops: s.ops.map(({ op, ...o }) => ({ ...o, size: op.length })), edits, keys: laptop.keys.size }
}
const inPage = () => page.evaluate(async () => {
  const text = (v) => (v instanceof Uint8Array ? Array.from(v, (c) => String.fromCharCode(c)).join('') : (v ?? ''))
  const seen = []
  const add = (v) => {
    if (v instanceof ArrayBuffer) v = new Uint8Array(v)
    if (ArrayBuffer.isView(v)) for (let i = 0; i < v.length; i += 8192) seen.push(String.fromCharCode(...v.subarray(i, i + 8192)))
    else if (v && typeof v === 'object') Object.entries(v).forEach(([k, x]) => (seen.push(` ${k}:`), add(x)))
    else seen.push(String(v))
  }
  const rows = {}
  for (const { name, version } of await indexedDB.databases()) {
    const db = await new Promise((ok, no) => Object.assign(indexedDB.open(name, version), { onsuccess: (e) => ok(e.target.result), onerror: no }))
    for (const store of db.objectStoreNames) {
      const all = await new Promise((ok) => (db.transaction(store).objectStore(store).getAll().onsuccess = (e) => ok(e.target.result)))
      add(all)
      rows[store] = all
    }
    db.close()
  }
  for (const s of [localStorage, sessionStorage]) for (const k of Object.keys(s)) add(s.getItem(k))
  for (const name of await caches.keys()) for (const req of await (await caches.open(name)).keys()) add(await (await (await caches.open(name)).match(req)).arrayBuffer())
  return {
    all: seen.join(''),
    docs: (rows.docs ?? []).map((d) => ({ id: d.id, path: d.path, base: d.base, server: d.server, bytes: !!d.bytes, sealed: text(d.delta), gen: d.walGen, key: d.key })),
    ops: (rows.ops ?? []).map((o) => ({ id: o.docId, gen: o.gen, op: text(o.op) })),
    holds: rows.holds ?? [],
    previews: (rows.previews ?? []).filter((p) => p.path.startsWith('remote:')).length,
  }
})
async function storedUntil(ok, what) {
  let s
  for (const until = Date.now() + 15_000; Date.now() < until; await page.waitForTimeout(100)) {
    s = await stored()
    if (await ok(s)) return s
  }
  throw new Error(`Timed out waiting until ${what}: ${JSON.stringify({ ...s, all: undefined, edits: undefined })}`)
}
/** Pieces of the file as it's compressed: its own, and what deflate makes of its text. */
async function packed(bytes) {
  const text = isZip(bytes) ? await (await JSZip.loadAsync(bytes)).file('word/document.xml').async('nodebuffer') : bytes
  return [bytes, ...[1, 6, 9].map((level) => deflateRawSync(text, { level }))].flatMap((b) => [0.3, 0.5, 0.7].map((p) => b.subarray(Math.floor(b.length * p), Math.floor(b.length * p) + 24).toString('latin1')))
}
async function nothingOf(name, bytes, s) {
  const near = [MARKER, Buffer.from(MARKER).toString('base64').slice(2, 18), 'Paragraph 150 of']
  const found = [...near, ...(isZip(bytes) ? await packed(bytes) : (await packed(bytes)).slice(3))].filter((x) => s.all.includes(x) || s.edits.includes(x))
  // Of what was typed, only the key makes sense.
  const typed = s.all.match(new RegExp(CLEAR))
  if (typed) found.push(typed[0])
  check(`${name}: nothing of the file is stored on this computer`, !found.length && !s.docs.some((d) => d.bytes), JSON.stringify(found))
}
const dialog = () => page.locator('.dialog')
const click = async (label) => {
  await dialog().getByRole('button', { name: label, exact: true }).click()
  await dialog().waitFor({ state: 'detached' })
}
/** Holds back a request until `open()`. `reached` resolves when one is there. */
function gate(cmd) {
  let open
  server.gate[cmd] = new Promise((r) => (open = r))
  const reached = new Promise((r) => (server.arrived[cmd] = r))
  return { reached, open: () => (delete server.gate[cmd], delete server.arrived[cmd], open()) }
}
/** Keeps the rows from being written until `open()`, by a transaction of another connection that doesn't end. */
async function lockRows() {
  await page.evaluate(async () => {
    const db = await new Promise((ok) => (indexedDB.open('writan-recovery').onsuccess = (e) => ok(e.target.result)))
    const store = db.transaction('docs', 'readwrite').objectStore('docs')
    window.__locked = true
    await new Promise((ok) => {
      const again = () => {
        ok()
        if (window.__locked) store.get('none').onsuccess = again
        else db.close()
      }
      store.get('none').onsuccess = again
    })
  })
  return { open: () => page.evaluate(() => void (window.__locked = false)) }
}
const save = () => page.evaluate(() => void window.__workspace.useWorkspace.getState().save(undefined, { quiet: true }).catch(() => {}))
/** Everything saved, closed and as it was at the start. */
async function clean() {
  for (const cmd of Object.keys(server.gate)) delete server.gate[cmd]
  if (!server.online) await reachable(true)
  // A part that failed can have left it so, and then nothing would be stored in the ones after it.
  laptop.readOnly = false
  const close = () => page.evaluate(async () => {
    const { useWorkspace } = window.__workspace
    useWorkspace.setState((s) => ({ tabs: s.tabs.map((t) => ({ ...t, dirty: false, recovered: false, waiting: undefined })) }))
    for (const t of [...useWorkspace.getState().tabs]) await useWorkspace.getState().closeTab(t.id)
  })
  // The last session's tabs can still be on their way after a reload.
  await storedUntil(async (s) => (await close(), !s.docs.length && !s.ops.length && !s.holds.length && !s.keys), 'nothing is stored')
  server.files = new Map([[MD, markdown], [OTHER, Buffer.from('# Other\n')], [DOCX, docx], [CSV, csv]])
  server.versions.clear()
  server.log = []
}
/** SHOTS=<folder> saves pictures there. */
const picture = (name, target) => (process.env.SHOTS ? shot(page, join(process.env.SHOTS, `${name}.png`), target) : null)

const kinds = [
  { name: 'Markdown', path: MD, bytes: markdown, type: typeMd },
  { name: 'Word', path: DOCX, bytes: docx, type: typeDocx },
]
/** About keys, and edits that are saved, moved or discarded while they're being stored. server-unsaved-races.mjs runs these, since all together would take longer than a browser test may in CI. */
const RACES = ['keys', 'stale', 'moved', 'unread', 'rounds', 'discard', 'stuck', 'elsewhere']
/** About what only some kinds of document have. server-unsaved-kinds.mjs runs these, for the same reason. */
const KINDS = ['pdf', 'pdf-comments', 'part', 'reload', 'cell', 'field']
/** Runs the parts named on the command line, or all but those. */
const wanted = process.argv.includes('--races') ? RACES : process.argv.includes('--kinds') ? KINDS : process.argv.slice(2)
async function part(name, run) {
  if (wanted.length ? !wanted.includes(name) : [...RACES, ...KINDS].includes(name)) return
  await clean()
  try {
    await run()
  } catch (err) {
    check(`${name}: finished`, false, String(err?.stack ?? err).slice(0, 600))
    const now = await page.evaluate(() => ({ tabs: window.__workspace.useWorkspace.getState().tabs.map((t) => ({ ...t, bytes: t.bytes?.length })), text: document.querySelector('.view[data-active="true"]')?.textContent.slice(0, 300) }))
    console.log(JSON.stringify({ ...now, stored: { ...(await stored()), all: undefined }, holds: [...server.holds], versions: [...server.versions.keys()], log: server.log.slice(-25) }).slice(0, 4000))
    await crash()
  }
}

try {
  await start(page)

  await part('template', async () => {
    const TYPE = 'application/vnd.openxmlformats-officedocument.wordprocessingml.'
    const retyped = async (bytes, from, to) => {
      const zip = await JSZip.loadAsync(bytes)
      zip.file('[Content_Types].xml', (await zip.file('[Content_Types].xml').async('string')).replace(`${TYPE}${from}.main+xml`, `${TYPE}${to}.main+xml`))
      return zip.generateAsync({ type: 'nodebuffer', compression: 'DEFLATE' })
    }
    const typeOf = async (bytes) => /wordprocessingml\.(\w+)\.main/.exec(await (await JSZip.loadAsync(bytes)).file('[Content_Types].xml').async('string'))[1]
    const local = async (path) => Buffer.from(await page.evaluate((p) => btoa(Array.from(window.__fake.files.get(p) ?? [], (c) => String.fromCharCode(c)).join('')), path), 'base64')
    const DOTX = '/home/eli/letter.dotx'
    const dotx = await retyped(docx, 'document', 'template')
    server.files.set(DOTX, dotx)
    const front = () => page.evaluate(() => {
      const { useWorkspace, getEditor } = window.__workspace
      const { tabs, activeId } = useWorkspace.getState()
      const t = tabs.find((t) => t.id === activeId)
      return { path: t?.path, near: t?.near, waiting: !!t?.waiting, dirty: t?.dirty, editor: !!getEditor(activeId) }
    })

    await reachable(false)
    await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), at(DOTX))
    check('a template on a server that is away waits for it', (await front()).waiting)
    check('and the session wouldn’t reopen it as a file to save over', !(await page.evaluate(() => localStorage.getItem('workspace.session') ?? '')).includes('letter.dotx'))
    await reachable(true)
    await page.waitForFunction(() => { const { useWorkspace, getEditor } = window.__workspace; const s = useWorkspace.getState(); const t = s.tabs.find((t) => t.id === s.activeId); return t && !t.waiting && getEditor(t.id) }, null, { timeout: 20_000 })
    const opened = await front()
    check('once it’s back, the tab is a new document with no file', opened.path === null && opened.near === at(DOTX), JSON.stringify(opened))
    await typeDocx('NEWLETTER ')
    // Longer than crash recovery waits after an edit.
    await page.waitForTimeout(6000)
    check('nothing of the template is kept on this computer', (await stored()).docs.length === 0)
    await page.evaluate(() => (window.__fake.savePath = '/home/eli/letter.docx'))
    await page.evaluate(() => window.__workspace.useWorkspace.getState().save())
    const saved = await local('/home/eli/letter.docx')
    const text = saved.length ? await (await JSZip.loadAsync(saved)).file('word/document.xml').async('string') : ''
    check('it saves as a document', text.includes('NEWLETTER') && (await typeOf(saved)) === 'document')
    check('the template on the server is as it was', server.files.get(DOTX).equals(dotx))

    // A copy kept here takes the type of the name picked for it.
    await openFile(DOCX)
    await typeDocx('COPYEDIT ')
    await storedUntil((s) => s.docs.some((d) => d.server), 'the edit is stored')
    await reachable(false)
    await page.evaluate((p) => { const ws = window.__workspace.useWorkspace.getState(); void ws.closeTab(ws.tabs.find((t) => t.path === p).id) }, at(DOCX))
    await dialog().waitFor()
    await page.evaluate(() => (window.__fake.savePath = '/home/eli/copy.dotx'))
    await click('Save a copy…')
    await page.waitForFunction(() => window.__fake.files.has('/home/eli/copy.dotx'))
    check('a copy saved as a template is one', (await typeOf(await local('/home/eli/copy.dotx'))) === 'template')
  })

  for (const { name, path, bytes, type } of kinds) {
    await part(`edits-${name}`, async () => {
      await openFile(path)
      await type('FIRSTEDIT ')
      let s = await storedUntil((s) => s.docs.length === 1 && s.holds.some((h) => h.placed), 'the edit is stored')
      await nothingOf(`${name}, first edit`, bytes, s)
      check(`${name}: the edit is stored on the version it was made on`, s.docs[0].base === sha(bytes) && s.docs[0].server === true && s.edits.includes('FIRSTEDIT'))
      check(`${name}: the server holds that version`, server.holds.has(`${path} ${sha(bytes)}`))

      // The editor can't give a list of its edits: a delta then, not a snapshot.
      await page.evaluate(() => {
        const { getEditor, useWorkspace } = window.__workspace
        const e = getEditor(useWorkspace.getState().activeId)
        if (e.takeRecoveryDelta) e.takeRecoveryDelta = () => null
      })
      await type('SECONDEDIT ')
      s = await storedUntil((s) => s.docs[0]?.delta > 0 && s.edits.includes('SECONDEDIT'), 'a delta is stored')
      await nothingOf(`${name}, as a delta`, bytes, s)

      put(path, Buffer.concat([bytes]))
      await crash(path)
      await ready(path)
      let text = await content(path)
      check(`${name}: after a crash the edits are back, once each`, times(text, 'FIRSTEDIT') === 1 && times(text, 'SECONDEDIT') === 1 && text.includes(MARKER))
      check(`${name}: and unsaved`, (await tab(path)).dirty)

      await type('THIRDEDIT ')
      s = await storedUntil((s) => s.edits.includes('THIRDEDIT'), 'the third edit is stored')
      await nothingOf(`${name}, after recovery`, bytes, s)
      await crash(path)
      await ready(path)
      text = await content(path)
      check(`${name}: edits made after that survive another crash`, ['FIRSTEDIT', 'SECONDEDIT', 'THIRDEDIT'].every((e) => times(text, e) === 1))

      // On a slow computer the editor may still be settling after the crash, which counts as a change
      // made during the save. Then it takes another, as autosave would do.
      for (let i = 0; i < 5 && (await tab(path)).dirty; i++) {
        await save()
        await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === p).dirty, at(path), { timeout: 4000 }).catch(() => {})
      }
      const now = () => `${path} ${sha(server.files.get(path))}`
      await storedUntil((s) => !s.docs.length && !s.ops.length && !s.keys && s.holds.length === 1 && server.holds.size === 1 && server.holds.has(now()), 'the save clears it')
      check(`${name}: a save clears them, and only the version the open tab has now is held`, sha(server.files.get(path)) !== sha(bytes))
    })

    // A save lands while newer edits exist, and the app crashes at each step after it.
    for (const [cmd, step] of [
      ['write_file', 'before the app hears of it'],
      ['unsaved_hold', 'before the new version is held'],
      ['unsaved_diff', 'before the edits are on the new version'],
      ['unsaved_key_new', 'before the new version’s key is used'],
      ['unsaved_key_delete', 'before the old key is deleted'],
      ['unsaved_release', 'before the old version is let go'],
      [null, 'after all of it'],
    ]) {
      await part(`save-${name}-${cmd}`, async () => {
        await openFile(path)
        await type('FIRSTEDIT ')
        await storedUntil((s) => s.docs.length === 1 && s.edits.includes('FIRSTEDIT') && s.holds.some((h) => h.placed), 'the first edit is stored')
        const landed = gate('write_file')
        await save()
        await landed.reached
        const saved = sha(server.files.get(path))
        await type('NEWEREDIT ')
        await storedUntil((s) => s.edits.includes('NEWEREDIT'), 'the newer edit is stored')
        if (cmd !== 'write_file') {
          const stop = cmd && gate(cmd)
          landed.open()
          if (stop) await stop.reached
          else await storedUntil((s) => s.docs[0]?.base === saved && s.holds.length === 1, 'the edits are on the new version')
        }
        const s = await stored()
        const moved = ['unsaved_release', 'unsaved_key_delete', null].includes(cmd)
        check(`${name}, crash ${step}: the edits are on the ${moved ? 'new' : 'old'} version`, s.docs.length === 1 && s.docs[0].base === (moved ? saved : sha(bytes)))
        check(`${name}, crash ${step}: which the server holds`, server.holds.has(`${path} ${s.docs[0].base}`))
        await nothingOf(`${name}, crash ${step}`, bytes, s)
        for (const c of Object.keys(server.gate)) delete server.gate[c]
        await crash(path)
        await ready(path)
        const text = await content(path)
        check(`${name}, crash ${step}: every edit is back, once`, times(text, 'FIRSTEDIT') === 1 && times(text, 'NEWEREDIT') === 1 && times(text, MARKER) === 1, `${times(text, 'FIRSTEDIT')} ${times(text, 'NEWEREDIT')} ${times(text, MARKER)}`)
        await storedUntil((s) => s.holds.length === 1 && server.holds.size === 1 && s.keys === 1, 'only the version in use is held')
        check(`${name}, crash ${step}: no other version stays held, and no other key is left`, laptop.keys.has((await stored()).docs[0].key))
      })
    }
  }

  await part('keys', async () => {
    const view = page.locator('.view[data-active="true"]')
    const kept = () => storedUntil((s) => s.docs.length === 1 && s.edits.includes('KEYEDIT') && s.holds.some((h) => h.placed), 'the edit is stored')

    await openFile(MD)
    let stop = gate('unsaved_key_new')
    await typeMd('KEYEDIT ')
    await stop.reached
    check('the key is there before anything it’s for', laptop.keys.size === 1 && !(await stored()).docs.length)
    for (const c of Object.keys(server.gate)) delete server.gate[c]
    await crash(MD)
    await ready(MD)
    await storedUntil((s) => !s.keys, 'the key is deleted')
    check('a crash with a key and no row: the file opens as it is, and the key goes', !(await tab(MD)).dirty && (await content(MD)) === markdown.toString())

    stop = gate('unsaved_key_new')
    await typeMd('KEYEDIT ')
    await stop.reached
    await save()
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === p).dirty, at(MD))
    stop.open()
    await page.waitForTimeout(500)
    await storedUntil((s) => !s.docs.length && !s.ops.length && !s.keys, 'nothing is stored')
    check('a save that lands while the edit is being encrypted leaves neither a row nor a key', server.files.get(MD).toString().includes('KEYEDIT'))

    put(MD, markdown)
    await crash(MD)
    await ready(MD)
    await typeMd('KEYEDIT ')
    await kept()
    stop = gate('unsaved_key_delete')
    await save()
    await stop.reached
    let s = await stored()
    check('a save deletes the row, then the key, then lets the version go', !s.docs.length && !s.ops.length && s.keys === 1 && server.holds.has(`${MD} ${sha(markdown)}`))
    for (const c of Object.keys(server.gate)) delete server.gate[c]
    await crash(MD)
    await ready(MD)
    await storedUntil((s) => !s.keys && s.holds.length === 1 && server.holds.size === 1, 'the key and the version go')
    check('a crash with the row gone and its key still there: the file opens as it was saved', !(await tab(MD)).dirty && times(await content(MD), 'KEYEDIT') === 1)

    for (const [what, harm] of [['missing', () => laptop.keys.clear()], ['another one', () => laptop.keys.forEach((_, k) => laptop.keys.set(k, randomBytes(32)))]]) {
      put(MD, markdown)
      await crash(MD)
      await ready(MD)
      await typeMd('KEYEDIT ')
      const { docs } = await kept()
      harm()
      await crash(MD)
      await view.getByText('Your unsaved edits couldn’t be put back').waitFor()
      check(`key ${what}: the tab says so, instead of an empty document`, /key/.test(await view.textContent()) && (await tab(MD)).waiting?.state === 'failed', await view.textContent())
      s = await stored()
      check(`key ${what}: the edits stay as they are`, s.docs.length === 1 && s.docs[0].key === docs[0].key && s.docs[0].delta === docs[0].delta)
      await picture(`key-${what.split(' ')[0]}`)
      await view.getByRole('button', { name: 'Discard edits' }).click()
      await ready(MD)
      await storedUntil((s) => !s.docs.length && !s.keys, 'they are deleted')
      check(`key ${what}: discarding them opens the file as it is`, (await content(MD)) === markdown.toString() && !(await tab(MD)).dirty)
    }

    await typeMd('KEYEDIT ')
    await kept()
    await page.evaluate(() => sessionStorage.setItem('noRecovery', '1'))
    await crash(MD)
    await ready(MD)
    await page.waitForTimeout(500)
    check('a launch that can’t read what’s stored keeps the keys', laptop.keys.size === 1)
    await page.evaluate(() => {
      sessionStorage.removeItem('noRecovery')
      window.__readable = true
    })
    await crash(MD)
    await ready(MD)
    check('and the next one has the edits back', times(await content(MD), 'KEYEDIT') === 1)
    await save()
    await storedUntil((s) => !s.docs.length && !s.keys, 'the save clears it')

    laptop.readOnly = true
    // The warning comes up while someone types, and the space after the word mustn't press its button.
    await typeMd('KEY')
    await dialog().waitFor()
    await page.keyboard.type('EDIT more ', { delay: 50 })
    await page.keyboard.press('Enter')
    check('what’s being typed when that fails doesn’t answer the warning', await dialog().isVisible())
    const text = await dialog().textContent()
    check('when no key can be written, it says the edits can’t be kept', /“notes” can’t be kept on this computer/.test(text) && /Read-only file system/.test(text), text)
    await picture('key-not-written', '.dialog')
    // Once they've stopped, a key does. What it kept from the document is typed again.
    await page.waitForTimeout(1100)
    await page.keyboard.press('Enter')
    await dialog().waitFor({ state: 'detached' })
    await typeMd('KEYEDIT ')
    s = await stored()
    check('and stores nothing', !s.docs.length && !s.ops.length && !s.keys)
    await reachable(false)
    await page.evaluate(() => window.__fake.emit('menu', 'quit'))
    await dialog().waitFor()
    check('nor says so when quitting', !/are kept on this computer/.test(await dialog().textContent()), await dialog().textContent())
    await dialog().getByRole('button', { name: 'Cancel' }).click()
    laptop.readOnly = false
    await reachable(true)
    await storedUntil((s) => s.docs.length === 1 && s.edits.includes('KEYEDIT'), 'it’s stored once a key can be written')
    check('once one can be, the edits are kept', true)
  })

  await part('stale', async () => {
    // Word's document is freed when recovery replaces the one the session had already opened.
    await openFile(DOCX)
    await typeDocx('KEYEDIT ')
    await storedUntil((s) => s.docs.length === 1 && s.holds.some((h) => h.placed), 'the edit is stored')
    await page.evaluate(() => sessionStorage.setItem('slowRecovery', '1'))
    await crash(DOCX)
    await page.waitForFunction((p) => {
      const { useWorkspace, getEditor } = window.__workspace
      const t = useWorkspace.getState().tabs.find((t) => t.path === p)
      return !t.dirty && (window.__early = getEditor(t.id)) && window.__docxEditor
    }, at(DOCX))
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty && !t.waiting), at(DOCX))
    await ready(DOCX)
    const said = await page.evaluate(() => window.__early.getBytes().then(() => 'bytes', (err) => String(err)))
    check('an editor whose document was replaced says so, and doesn’t use the freed one', /still loading/.test(said), said)
    check('the one that replaced it has the edit', (await content(DOCX)).includes('KEYEDIT'))
    await page.evaluate(() => sessionStorage.removeItem('slowRecovery'))
  })

  await part('moved', async () => {
    // Save As to the server while what was to be stored of a file from here waits its turn, behind another tab's.
    const local = (path) => page.waitForFunction((p) => {
      const { useWorkspace, getEditor } = window.__workspace
      const t = useWorkspace.getState().tabs.find((t) => t.path === p)
      return t && getEditor(t.id) && (t.kind !== 'docx' || (window.__docxEditor && !window.__docxEditor.progressive))
    }, path)
    const show = (path) => page.evaluate((p) => {
      const ws = window.__workspace.useWorkspace.getState()
      ws.activate(ws.tabs.find((t) => t.path === p).id)
    }, path)
    for (const [what, path, type, before] of [['snapshot', LOCAL, typeMd, false], ['first op-log', HERE, typeDocx, false], ['op-log entry', HERE, typeDocx, true]]) {
      await clean()
      await openFile(OTHER)
      await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), path)
      await local(path)
      if (before) {
        await type('here ')
        await storedUntil((s) => s.docs.length === 1, 'the file from here is stored')
      }
      await activate(OTHER)
      await typeMd('CSVEDIT ')
      await storedUntil((s) => s.docs.some((d) => d.server), 'the other tab is stored')
      const lock = await lockRows()
      // This one waits for the rows, and everything after it for this one.
      await typeMd('CSVEDIT ')
      await page.waitForTimeout(1300)
      await show(path)
      await type('KEYEDIT ')
      await page.waitForTimeout(1300)
      const landed = gate('write_file')
      const to = `/home/eli/moved-${what.replace(' ', '-')}${path === HERE ? '.docx' : '.md'}`
      await page.evaluate((to) => {
        window.__fake.savePath = to
        void window.__workspace.useWorkspace.getState().save(undefined, { saveAs: true })
      }, at(to))
      await landed.reached
      await type('NEWEREDIT ')
      landed.open()
      await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty), at(to))
      const start = written.length
      await lock.open()
      const s = await storedUntil((s) => s.docs.some((d) => d.path === at(to) && d.server) && s.edits.includes('NEWERED'), 'its newer edit is stored')
      check(`Save As to a server while a ${what} waits: nothing of it is stored in the clear`, written.length === start && !s.docs.some((d) => d.bytes), JSON.stringify(written.slice(start)))
      await crash(to)
      await ready(to)
      check(`Save As to a server while a ${what} waits: a crash loses nothing`, times(await content(to), 'KEYEDIT') === 1 && times(await content(to), 'NEWEREDIT') === 1)
    }
  })

  await part('elsewhere', async () => {
    // Save As from one file on the server to another while the first edit's key is being made.
    const to = '/home/eli/elsewhere.md'
    await openFile(MD)
    const stop = gate('unsaved_key_new')
    await typeMd('KEYEDIT ')
    await stop.reached
    const landed = gate('write_file')
    await page.evaluate((to) => {
      window.__fake.savePath = to
      void window.__workspace.useWorkspace.getState().save(undefined, { saveAs: true })
    }, at(to))
    await landed.reached
    await typeMd('NEWEREDIT ')
    landed.open()
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty), at(to))
    await page.evaluate(() => (window.__rows = []))
    stop.open()
    await storedUntil((s) => s.docs.length === 1 && s.docs[0].path === at(to) && s.edits.includes('NEWERED') && s.keys === 1, 'the edit is stored for the new file')
    const rows = await page.evaluate(() => window.__rows)
    check('edits of a file that Save As moved meanwhile are stored for where it is now', rows.every((r) => r.path === at(to)), JSON.stringify(rows))
    await crash(to)
    await ready(to)
    check('and come back there, once', times(await content(to), 'KEYEDIT') === 1 && times(await content(to), 'NEWEREDIT') === 1)

    // Typed once, while the Save As is written, and the file moves while the delta is made: nothing else has it stored.
    await clean()
    await openFile(MD)
    const lands = gate('write_file')
    const made = gate('unsaved_diff')
    await page.evaluate((to) => {
      window.__fake.savePath = to
      void window.__workspace.useWorkspace.getState().save(undefined, { saveAs: true })
    }, at(to))
    await lands.reached
    await typeMd('KEYEDIT ')
    await made.reached
    lands.open()
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty), at(to))
    made.open()
    await storedUntil((s) => s.docs.length === 1 && s.docs[0].path === at(to) && s.edits.includes('KEYED'), 'an edit made during a Save As is stored for the new file')
    check('also one typed while Save As was writing the file', true)
  })

  await part('part', async () => {
    // The op-log has an entry this engine can't apply, from a newer Writan say.
    const XLSX = '/home/eli/budget.xlsx'
    const PPTX = '/home/eli/deck.pptx'
    server.files.set(XLSX, readFileSync(new URL('../samples/L1-layout-check.xlsx', import.meta.url)))
    server.files.set(PPTX, readFileSync(new URL('../samples/L1-layout-check.pptx', import.meta.url)))
    const typeSheet = (text) => page.evaluate((text) => window.__sheets.run({ cmd: 'input', sheet: 0, row: 30, col: 1, text }), text)
    const typeSlide = (text) => page.evaluate((text) => window.__slides.run({ cmd: 'notes', index: 0, text }), text)
    for (const [name, path, type, engine] of [['Word', DOCX, typeDocx, '__docxEditor'], ['Excel', XLSX, typeSheet, '__sheets'], ['PowerPoint', PPTX, typeSlide, '__slides']]) {
      const original = server.files.get(path)
      await openFile(path)
      await page.waitForFunction((e) => window[e], engine)
      await type('KEYEDIT ')
      let s = await storedUntil((s) => s.docs.length === 1 && s.ops.length === 1 && s.holds.some((h) => h.placed), 'the edit is stored')
      const iv = randomBytes(12)
      const seal = createCipheriv('aes-256-gcm', laptop.keys.get(s.docs[0].key), iv)
      const op = Buffer.concat([iv, seal.update('{"steps":[{"a newer Writan":1}],"media":null,"extra":null}'), seal.final(), seal.getAuthTag()]).toString('base64')
      await page.evaluate(async (op) => {
        const db = await new Promise((ok) => (indexedDB.open('writan-recovery-wal').onsuccess = (e) => ok(e.target.result)))
        const store = db.transaction('ops', 'readwrite').objectStore('ops')
        const [first] = await new Promise((ok) => (store.getAll().onsuccess = (e) => ok(e.target.result)))
        await new Promise((ok) => (store.put({ ...first, seq: first.seq + 1, op: Uint8Array.from(atob(op), (c) => c.charCodeAt(0)) }).onsuccess = ok))
        db.close()
      }, op)
      await page.evaluate(() => sessionStorage.setItem('autosave', '1'))
      await crash(path)
      const said = await dialog().waitFor({ timeout: 8000 }).then(() => dialog().textContent(), () => 'nothing')
      check(`${name}, part of the edits: it says that some are missing`, /not all of them/.test(said), said)
      if (said !== 'nothing') {
        await picture(`part-${name}`, '.dialog')
        await click('OK')
      }
      await page.waitForTimeout(2500)
      check(`${name}, part of the edits: the server’s file isn’t touched`, server.files.get(path) === original)
      s = await stored()
      check(`${name}, part of the edits: the whole log stays, with its key`, s.docs.length === 1 && s.ops.length === 2 && s.keys === 1 && s.edits.includes('a newer Writan'), JSON.stringify([s.docs, s.ops, s.keys]))
      await page.waitForFunction((e) => window[e], engine)
      await type('SECONDEDIT ')
      await page.waitForTimeout(2500)
      s = await stored()
      check(`${name}, part of the edits: nor does typing change that`, server.files.get(path) === original && s.ops.length === 2)
      const slow = gate('write_file')
      await save()
      await slow.reached
      check(`${name}, part of the edits: until the person saves it`, server.files.get(path) !== original)
      const saved = sha(server.files.get(path))
      await type('THIRDEDIT ')
      await page.waitForTimeout(1500)
      slow.open()
      // Autosave would soon clear it.
      const next = gate('write_file')
      s = await storedUntil((s) => s.docs[0]?.base === saved && s.edits.includes('THIR'), 'what was typed during the save is kept, on what was saved').catch(() => null)
      check(`${name}, part of the edits: what’s typed while that save is under way is kept`, !!s, s ? '' : JSON.stringify(await stored().then((s) => [s.docs, s.ops, s.edits.slice(0, 600)])) + saved)
      next.open()
      for (const until = Date.now() + 10_000; !(await storedText(path)).includes('THIRDEDIT') && Date.now() < until; ) await page.waitForTimeout(100)
      check(`${name}, part of the edits: and autosaved again`, (await storedText(path)).includes('THIRDEDIT'))
      await page.evaluate(() => sessionStorage.removeItem('autosave'))
      await crash()
      await clean()
      server.files.set(XLSX, readFileSync(new URL('../samples/L1-layout-check.xlsx', import.meta.url)))
      server.files.set(PPTX, readFileSync(new URL('../samples/L1-layout-check.pptx', import.meta.url)))
    }
  })

  await part('unread', async () => {
    // The rows can be read at launch, and their op-log can't.
    await openFile(DOCX)
    await typeDocx('LOSTEDIT ')
    await storedUntil((s) => s.docs.length === 1 && s.ops.length === 1 && s.holds.some((h) => h.placed), 'the edit is stored')
    await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), HERE)
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && !t.deferred), HERE)
    await page.waitForFunction(() => !/ZEBRA/.test(document.querySelector('.view[data-active="true"]')?.textContent ?? 'ZEBRA') && window.__docxEditor)
    await typeDocx('here too ')
    const before = await storedUntil((s) => s.docs.length === 2 && s.ops.length === 2, 'both are stored')
    await page.evaluate(() => sessionStorage.setItem('noOps', '1'))
    await crash()
    await dialog().waitFor()
    const text = await dialog().textContent()
    check('an op-log that can’t be read: it says which edits couldn’t be', /Couldn’t read your unsaved changes to/.test(text) && text.includes('“report”') && text.includes('“Library Update”') && /still kept/.test(text), text)
    await picture('unread', '.dialog')
    await click('OK')
    await page.waitForTimeout(1500)
    await page.evaluate(() => (window.__readable = true))
    const s = await stored()
    check('an op-log that can’t be read: everything stays as it was', JSON.stringify([s.docs, s.ops, s.keys]) === JSON.stringify([before.docs, before.ops, before.keys]), JSON.stringify([s.docs, s.ops, s.keys]))
    check('and the server still holds the version', server.holds.has(`${DOCX} ${sha(docx)}`))
    await page.evaluate(() => sessionStorage.removeItem('noOps'))
    await crash(DOCX)
    await ready(DOCX)
    check('the next launch has them back', (await content(DOCX)).includes('LOSTEDIT') && (await stored()).docs.length === 2)
  })

  await part('rounds', async () => {
    // Saved, and typed in again, while the first round's document is still being made into a delta.
    await openFile(MD)
    const stop = gate('unsaved_diff')
    await typeMd('FIRSTEDIT ')
    await stop.reached
    await save()
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === p).dirty, at(MD))
    await typeMd('SECONDEDIT ')
    await page.evaluate(() => (window.__rows = []))
    stop.open()
    await storedUntil((s) => s.docs.length === 1 && s.edits.includes('SECONDEDIT'), 'the second round is stored')
    const bases = await page.evaluate(() => window.__rows)
    check('a delta of edits that were saved meanwhile isn’t stored', bases.every(({ base }) => base === sha(server.files.get(MD))), JSON.stringify(bases))
  })

  await part('discard', async () => {
    // Quitting without them while they're being stored for the first time, for a moment or for longer than Writan waits.
    for (const [how, held, closed] of [['', 300], [', slowly,', 5500], [', slowly, in a tab closed before that,', 5500, true]]) {
    await clean()
    await openFile(MD)
    const lock = await lockRows()
    await typeMd('LOSTEDIT ')
    for (const until = Date.now() + 5000; !laptop.keys.size && Date.now() < until; ) await page.waitForTimeout(50)
    await page.waitForTimeout(300)
    if (closed) await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
    else await page.evaluate(() => window.__fake.emit('menu', 'quit'))
    await dialog().waitFor()
    await dialog().getByRole('button', { name: /Don.t Save/ }).click()
    if (closed) {
      await page.waitForFunction(() => !window.__workspace.useWorkspace.getState().tabs.length)
      await page.evaluate(() => window.__fake.emit('menu', 'quit'))
    }
    await page.waitForTimeout(held)
    await lock.open()
    await page.waitForFunction(() => window.__remote.quit === 1)
    await page.waitForTimeout(500)
    const s = await stored()
    check(`edits discarded while they were${how} being stored are gone`, !s.docs.length && !s.ops.length && !s.keys, JSON.stringify([s.docs, s.ops, s.keys]))
    await crash()
    await openFile(MD)
    check('and don’t come back', !(await tab(MD)).dirty && !(await content(MD)).includes('LOSTEDIT'))
    }
  })

  await part('cell', async () => {
    // A workbook with a cell still open: its text is kept as well, and never in the clear.
    const XLSX = '/home/eli/budget.xlsx'
    server.files.set(XLSX, readFileSync(new URL('../samples/L1-layout-check.xlsx', import.meta.url)))
    await openFile(XLSX)
    await page.waitForFunction(() => window.__sheets)
    await page.evaluate(() => {
      window.__sheets.run({ cmd: 'input', sheet: 0, row: 30, col: 1, text: 'KEYEDIT' })
      window.__sheets.run({ cmd: 'select', sheet: 0, anchor: [31, 1], focus: [31, 1] })
    })
    await page.locator('.view[data-active="true"] .sg-body').focus().catch(() => {})
    await page.keyboard.type('SECONDEDIT')
    const s = await storedUntil((s) => s.docs.length === 1 && s.edits.includes('KEYEDIT') && s.edits.includes('SECONDEDIT'), 'both are stored')
    check('neither in the clear', !/KEYEDIT|SECONDEDIT/.test(s.all) && !s.docs.some((d) => d.bytes))
    await crash(XLSX)
    await ready(XLSX)
    const cell = page.locator('.view[data-active="true"] .sg-editor')
    check('an open cell in a server’s workbook is open again', (await cell.inputValue({ timeout: 8000 }).catch(() => '')) === 'SECONDEDIT')
    await cell.press('Escape')
    await storedUntil((s) => s.edits.includes('KEYEDIT') && !s.edits.includes('SECONDEDIT'), 'what was dropped is deleted')
    await save()
    await storedUntil((s) => !s.docs.length && !s.ops.length && !s.keys, 'the save clears it')
    check('and saving clears it all', true)
  })

  await part('reload', async () => {
    // The app's own files have just changed: what isn't loaded by now can't be.
    await openFile(MD)
    await page.route(/recoveryQuit/, (r) => r.abort())
    await typeMd('KEYEDIT ')
    await Promise.all([page.waitForEvent('load'), page.evaluate(() => window.__fake.emit('frontend-reload', null))])
    await page.unroute(/recoveryQuit/)
    await page.waitForFunction((p) => window.__workspace?.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty), at(MD), { timeout: 8000 }).catch(() => {})
    await ready(MD)
    check('a reload keeps the last edits without loading anything', (await content(MD)).includes('KEYEDIT'))
  })

  await part('stuck', async () => {
    await openFile(MD)
    for (const last of [false, true]) {
      if (!last) laptop.stuck = 1
      await typeMd('KEYEDIT ')
      await storedUntil((s) => s.docs.length === 1, 'the edit is stored')
      await save()
      await storedUntil((s) => !s.docs.length && s.keys === (last ? 0 : 1), 'the keys are as they should be')
    }
    check('a key that couldn’t be deleted goes with the next one', !laptop.keys.size)
    laptop.stuck = 1
    await typeMd('KEYEDIT ')
    await storedUntil((s) => s.docs.length === 1, 'the edit is stored')
    await save()
    await storedUntil((s) => !s.docs.length && s.keys === 1, 'its key is still there')
    await crash(MD)
    await ready(MD)
    await storedUntil((s) => !s.keys, 'the launch deletes it')
    check('or at the next launch', !(await tab(MD)).dirty)

    // The last server is removed before that launch.
    await page.evaluate(() => sessionStorage.setItem('noServers', '1'))
    await typeMd('KEYEDIT ')
    await storedUntil((s) => s.docs.length === 1, 'the edit is stored')
    laptop.keys.set('f'.repeat(32), randomBytes(32))
    await crash(MD)
    await storedUntil((s) => s.keys === 1, 'the key nothing needs is deleted')
    check('without servers, the key of edits that are still stored is kept', laptop.keys.has((await stored()).docs[0].key))
    await clean()
    await page.waitForFunction(() => !localStorage.getItem('workspace.session')?.includes('remote:'))
    laptop.keys.set('f'.repeat(32), randomBytes(32))
    await crash()
    await storedUntil((s) => !s.keys, 'the launch deletes it')
    const loaded = await page.evaluate(() => performance.getEntriesByType('resource').some((r) => r.name.includes('serverEdits')))
    check('a launch without servers or edits deletes a key that was left, and doesn’t load the code for servers', !loaded)
    await page.evaluate(() => sessionStorage.removeItem('noServers'))
    await crash()
  })

  await part('field', async () => {
    // A PDF whose form field is all that was typed in: also when it's dropped, and typed in again.
    const FORM = '/home/eli/form.pdf'
    const objects = ['<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /DA (/Helv 10 Tf 0 g) >> >>', '<< /Type /Pages /Kids [3 0 R] /Count 1 >>', '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R] >>', '<< /Type /Annot /Subtype /Widget /FT /Tx /T (Name) /Rect [72 700 272 720] /P 3 0 R /F 4 >>']
    let pdf = '%PDF-1.7\n'
    const offsets = objects.map((o, i) => [pdf.length, (pdf += `${i + 1} 0 obj\n${o}\nendobj\n`)][0])
    pdf += `xref\n0 5\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n${pdf.length}\n%%EOF\n`
    server.files.set(FORM, Buffer.from(pdf, 'latin1'))
    await openFile(FORM)
    const field = page.locator('.view[data-active="true"] .form-field[aria-label="Name"]')
    const back = (text) => page.waitForFunction((t) => document.activeElement?.matches('.form-field') && document.activeElement.value === t, text, { timeout: 8000 }).then(() => true, () => false)
    await field.click()
    await page.keyboard.type('KEYEDIT')
    const s = await storedUntil((s) => s.docs.length === 1 && s.edits.includes('KEYEDIT'), 'what was typed is stored')
    check('a form field’s text isn’t stored in the clear', !s.all.includes('KEYEDIT') && !s.docs.some((d) => d.bytes))
    await crash(FORM)
    check('a form field in a server’s PDF is open again', await back('KEYEDIT'))
    await page.keyboard.type('MORE ')
    await storedUntil((s) => s.edits.includes('MORE '), 'what was added is stored')
    await page.keyboard.press('Escape')
    await storedUntil((s) => !s.edits.includes('KEYEDIT'), 'what was dropped is deleted')
    await field.click()
    await page.keyboard.type('SECONDEDIT')
    await storedUntil((s) => s.edits.includes('SECONDEDIT'), 'what was typed in it after that is stored')
    await crash(FORM)
    check('and again when it was dropped and typed in again', await back('SECONDEDIT'))
    await save()
    await storedUntil((s) => !s.docs.length && !s.ops.length && !s.keys, 'the save clears it')
    check('and a save puts it in', server.files.get(FORM).includes('(SECONDEDIT)'))
  })

  await part('pdf', async () => {
    server.files.set(PDF, readFileSync(new URL('../samples/dark-pages.pdf', import.meta.url)))
    const original = server.files.get(PDF)
    await openFile(PDF)
    const turn = page.locator('.view[data-active="true"]').getByRole('button', { name: /Rotate.*(right|clockwise)/i }).first()
    if (!(await turn.count())) await page.evaluate(() => window.__workspace.useWorkspace.getState().toggleRight('pdf'))
    // As a delta, not a list of edits: replaying those counts as editing by itself.
    await page.evaluate(() => {
      const { getEditor, useWorkspace } = window.__workspace
      getEditor(useWorkspace.getState().activeId).takeRecoveryDelta = () => null
    })
    await turn.click()
    await storedUntil((s) => s.docs[0]?.delta > 0 && !s.ops.length && s.holds.some((h) => h.placed), 'the turned page is stored')
    await page.evaluate(() => sessionStorage.setItem('autosave', '1'))
    // Slower than autosave: it has to start from when the editor has them, not from when the tab is back.
    const slow = gate('unsaved_apply')
    await crash(PDF)
    await slow.reached
    await page.waitForTimeout(2500)
    slow.open()
    for (const until = Date.now() + 15_000; server.files.get(PDF) === original && Date.now() < until; ) await page.waitForTimeout(100)
    check('a PDF’s edits that come back are saved by themselves', server.files.get(PDF) !== original && /\/Rotate 90/.test(server.files.get(PDF).toString('latin1')))
    await page.evaluate(() => sessionStorage.removeItem('autosave'))
    await crash()
  })

  await part('pdf-comments', async () => {
    server.files.set(PDF, Buffer.from(commentsPdf, 'latin1'))
    await openFile(PDF)
    const view = page.locator('.view[data-active="true"]')
    const card = view.locator('.annot-note')
    const pick = async (name) => {
      await page.keyboard.press('Escape')
      await view.getByRole('button', { name }).focus()
      await page.keyboard.press('Enter')
      await card.waitFor()
    }
    await view.getByRole('button', { name: 'Note by Ada: Leave me' }).waitFor()
    await pick('Note by Ada: At the bottom')
    await card.getByRole('button', { name: 'Delete comment' }).click()
    await card.waitFor({ state: 'detached' })
    await pick('Note by Ada: Leave me')
    await card.getByRole('button', { name: 'Edit comment' }).click()
    await card.locator('textarea').fill('NOTEEDIT')
    await page.keyboard.press('Control+Enter')
    await storedUntil((s) => s.edits.includes('NOTEEDIT') && s.edits.includes('removeMarks') && s.holds.some((h) => h.placed), 'both comment edits are stored')
    await crash(PDF)
    await view.getByRole('button', { name: 'Note by Ada: NOTEEDIT' }).waitFor()
    check('PDF comments: the edit is back, and the deleted one gone', (await view.getByRole('button', { name: /At the bottom/ }).count()) === 0)
    await page.evaluate(() => window.__workspace.useWorkspace.getState().save(window.__workspace.useWorkspace.getState().activeId))
    const saved = server.files.get(PDF).toString('latin1')
    check('PDF comments: saved on the server', saved.includes('NOTEEDIT') && !saved.includes('At the bottom'))
  })

  await part('csv', async () => {
    await openFile(CSV)
    await page.waitForFunction(() => window.__sheets)
    await page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 3, col: 1, text: 'CSVEDIT' }))
    const s = await storedUntil((s) => s.docs.length === 1 && s.edits.includes('CSVEDIT') && s.holds.some((h) => h.placed), 'the edit is stored')
    await nothingOf('CSV', csv, s)
    await crash(CSV)
    await ready(CSV)
    const text = await content(CSV)
    check('CSV: the edit is back', times(text, 'CSVEDIT') === 1 && text.includes(MARKER))
  })

  await part('mixed', async () => {
    // A launch while the server is away, with files from here and from there open.
    const paths = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => t.path))
    const recents = () => page.evaluate(() => window.__workspace.useWorkspace.getState().recents.map((r) => r.path))
    const opened = async (path) => {
      await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths([p]), path)
      await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p), path)
    }
    for (const p of [at(OTHER), LOCAL, at(MD)]) await opened(p)
    await ready(MD)
    const all = JSON.stringify([at(OTHER), LOCAL, at(MD)])
    await page.waitForFunction((n) => JSON.parse(localStorage.getItem('workspace.session') ?? '{}').paths?.length === n, 3)
    await reachable(false)
    for (const launch of ['first', 'second']) {
      await crash(MD)
      const view = page.locator('.view[data-active="true"]')
      await view.getByText('Waiting for bbb').waitFor()
      check(`${launch} launch offline: every tab is there, in order`, JSON.stringify(await paths()) === all, JSON.stringify(await paths()))
      await activate(OTHER)
      await view.getByText('“other” opens when bbb can be reached.').waitFor()
      await page.evaluate((p) => {
        const ws = window.__workspace.useWorkspace.getState()
        ws.activate(ws.tabs.find((t) => t.path === p).id)
      }, LOCAL)
      await page.waitForFunction((p) => {
        const { useWorkspace, getEditor } = window.__workspace
        return getEditor(useWorkspace.getState().tabs.find((t) => t.path === p).id)
      }, LOCAL)
      check(`${launch} launch offline: the file from here opens`, !(await dialog().count()))
      check(`${launch} launch offline: nothing leaves Recent`, (await recents()).filter((p) => [at(OTHER), LOCAL, at(MD)].includes(p)).length === 3)
      const saved = await page.evaluate(() => JSON.parse(localStorage.getItem('workspace.session')).paths)
      check(`${launch} launch offline: the saved session keeps them`, JSON.stringify(saved) === all, JSON.stringify(saved))
    }
    await reachable(true)
    await page.waitForFunction((ps) => window.__workspace.useWorkspace.getState().tabs.filter((t) => ps.includes(t.path)).every((t) => !t.waiting), [at(OTHER), at(MD)])
    await activate(MD)
    await ready(MD)
    await activate(OTHER)
    await ready(OTHER)
    check('they open when the server is back', (await content(MD)).includes(MARKER) && (await content(OTHER)).includes('Other'))
  })

  await part('offline', async () => {
    await openFile(OTHER)
    await openFile(MD)
    await storedUntil((s) => s.holds.length === 2 && s.holds.every((h) => h.placed), 'the open versions are held')
    await reachable(false)
    await typeMd('AWAYEDIT ')
    const s = await storedUntil((s) => s.docs.length === 1, 'an edit is stored while the server is away')
    await nothingOf('Offline', markdown, s)
    check('the server held that version before the first edit', server.holds.has(`${MD} ${sha(markdown)}`))
    await crash(MD)
    const view = page.locator('.view[data-active="true"]')
    await view.getByText('Waiting for bbb').waitFor()
    const text = await view.textContent()
    check('the tab says which server it waits for, and that the edits are kept', /unsaved edits to “notes” are kept on this computer/.test(text), text)
    check('and what ssh said, without a code', /No route to host/.test(text) && !text.includes('__WRITAN'), text)
    await picture('waiting-edits')
    await view.getByRole('button', { name: 'Retry' }).click()
    await page.waitForFunction(() => window.__remote.retries === 1)
    await view.getByText('Waiting for bbb').waitFor()
    check('Retry connects, and a failed one goes on waiting', true)
    check('a tab without edits stays too', !!(await tab(OTHER)))
    await activate(OTHER)
    await view.getByText('“other” opens when bbb can be reached.').waitFor()
    await activate(MD)
    await crash(OTHER)
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty), at(MD))
    check('and after another launch', !!(await tab(OTHER)) && (await tab(MD)).dirty)
    await activate(OTHER)
    await view.getByText('“other” opens when bbb can be reached.').waitFor()
    check('the edits are still stored', (await stored()).edits.includes('AWAYEDIT'))
    await reachable(true)
    await ready(MD)
    await ready(OTHER)
    check('both open by themselves when the server is back', (await content(MD)).includes('AWAYEDIT') && !(await tab(OTHER)).dirty)
    await storedUntil((s) => s.holds.some((h) => h.placed), 'the version is held')
    check('and the version is held then', server.holds.has(`${MD} ${sha(markdown)}`))
  })

  await part('early', async () => {
    await openFile(MD)
    await typeMd('EARLYEDIT ')
    await storedUntil((s) => s.docs.length === 1 && s.holds.some((h) => h.placed), 'the edit is stored')
    server.files.set(MD, Buffer.from('# Somebody else’s\n'))
    server.versions.set(sha(markdown), markdown)
    await page.evaluate(() => sessionStorage.setItem('slowRecovery', '1'))
    await crash(MD)
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p && t.dirty), at(MD))
    await ready(MD)
    check('a server that’s online before the stored edits are read keeps their version', (await content(MD)).includes('EARLYEDIT') && server.holds.has(`${MD} ${sha(markdown)}`))
    await page.evaluate(() => sessionStorage.removeItem('slowRecovery'))
  })

  await part('gone', async () => {
    await openFile(MD)
    await typeMd('LOSTEDIT ')
    await storedUntil((s) => s.docs.length === 1 && s.holds.some((h) => h.placed), 'the edit is stored')
    server.holds.clear()
    server.files.set(MD, Buffer.from('# Somebody else’s\n'))
    await crash(MD)
    const view = page.locator('.view[data-active="true"]')
    await view.getByText('Your unsaved edits couldn’t be put back').waitFor()
    const text = await view.textContent()
    check('it says the version is gone and the edits are kept', /bbb no longer has the version of “notes”/.test(text) && /still kept on this computer/.test(text), text)
    await picture('edits-gone')
    await view.getByRole('button', { name: 'Keep edits' }).click()
    await ready(MD)
    check('Keep edits opens the file as it is now', (await content(MD)).includes('Somebody') && !(await tab(MD)).dirty)
    check('with the edits still stored', (await stored()).edits.includes('LOSTEDIT'))
    await crash(MD)
    await view.getByRole('button', { name: 'Discard edits' }).waitFor()
    check('and offered again the next time', true)

    await page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
    await dialog().waitFor()
    check('closing asks about them', /Keep your unsaved edits to “notes”/.test(await dialog().textContent()))
    await picture('edits-gone-close', '.dialog')
    await click('Cancel')
    await view.getByRole('button', { name: 'Discard edits' }).click()
    await ready(MD)
    await storedUntil((s) => !s.docs.length, 'they are deleted')
    check('Discard edits deletes them and opens the file', !(await tab(MD)).dirty && !(await stored()).edits.includes('LOSTEDIT'))
  })

  await part('close', async () => {
    const close = () => page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
    const edit = async () => {
      if (!(await tab(MD))) await openFile(MD)
      await typeMd('CLOSEEDIT ')
      await storedUntil((s) => s.docs.length === 1, 'the edit is stored')
      if (server.online) await reachable(false)
      await close()
      await dialog().waitFor()
    }
    await edit()
    const text = await dialog().textContent()
    check('closing says the server doesn’t have the changes', text.includes('bbb doesn’t have your changes to “notes” yet'), text)
    check('with a choice of what to do', JSON.stringify(await dialog().getByRole('button').allTextContents()) === JSON.stringify(['Discard', 'Cancel', 'Save a copy…', 'Wait for bbb']))
    await picture('close-offline', '.dialog')
    await click('Cancel')
    check('Cancel leaves the tab', (await tab(MD))?.dirty)

    await close()
    await dialog().waitFor()
    await click('Wait for bbb')
    check('Wait keeps it open', (await tab(MD))?.dirty)
    await reachable(true)
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p), at(MD))
    check('and closes it once the server has the changes', server.files.get(MD).toString().includes('CLOSEEDIT'))
    await storedUntil((s) => !s.docs.length && !s.holds.length, 'nothing is left')
    check('and the app forgets its hashes', await page.evaluate((p) => window.__remote.forgot.includes(p), at(MD)))

    server.files.set(MD, markdown)
    await edit()
    await click('Wait for bbb')
    await typeMd('MORE ')
    await reachable(true)
    await page.waitForTimeout(1500)
    check('typing in it again keeps it open', (await tab(MD))?.dirty)
    await reachable(false)

    await close()
    await dialog().waitFor()
    await page.evaluate(() => (window.__fake.savePath = null))
    await click('Save a copy…')
    check('Save a copy, cancelled, leaves the tab', !!(await tab(MD)))
    await close()
    await dialog().waitFor()
    await page.evaluate(() => (window.__fake.savePath = '/home/eli/copy.md'))
    await click('Save a copy…')
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p), at(MD))
    check('Save a copy saves one here and closes the tab', await page.evaluate(() => new TextDecoder().decode(window.__fake.files.get('/home/eli/copy.md')).includes('CLOSEEDIT')))
    await storedUntil((s) => !s.docs.length, 'the edits are gone')

    await reachable(true)
    await edit()
    await click('Discard')
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p), at(MD))
    await storedUntil((s) => !s.docs.length, 'the edits are deleted')
    check('Discard deletes the edits', server.files.get(MD).equals(markdown))
    check('and the hold is released when the server is back', server.holds.size === 1)
    await reachable(true)
    await storedUntil((s) => !s.holds.length, 'the hold is released')
    check('as it is', !server.holds.size)

    // A tab still waiting after a launch can be told to wait too.
    await edit()
    await click('Cancel')
    await crash(MD)
    await page.getByText('Waiting for bbb').waitFor()
    await close()
    await dialog().waitFor()
    check('a tab that isn’t open yet has no copy to save', !(await dialog().textContent()).includes('Save a copy'))
    await click('Wait for bbb')
    await reachable(true)
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === p), at(MD), { timeout: 20_000 })
    check('it opens, saves and closes when the server is back', server.files.get(MD).toString().includes('CLOSEEDIT'))

    // Only the person can say whether a signature may become invalid, so that tab doesn't close by itself.
    const PDF = '/home/eli/signed.pdf'
    server.files.set(PDF, Buffer.from(signedPdf(), 'latin1'))
    await openFile(PDF)
    await page.locator('.view[data-active="true"]').getByRole('button', { name: 'Rotate right', exact: true }).click()
    await page.waitForFunction((p) => window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === p).dirty, at(PDF))
    await reachable(false)
    await close()
    await dialog().waitFor()
    await click('Wait for bbb')
    await activateHome()
    await reachable(true)
    await dialog().waitFor()
    const question = await dialog().textContent()
    const front = await page.evaluate((p) => { const s = window.__workspace.useWorkspace.getState(); return s.tabs.find((t) => t.path === p)?.id === s.activeId }, at(PDF))
    check('a signed PDF that waits comes to the front and asks', question.includes('signature') && front, question)
    await page.keyboard.type('more ')
    check('what’s being typed when it comes up doesn’t answer it', await dialog().isVisible())
    check('and isn’t saved before the answer', server.files.get(PDF).toString('latin1') === signedPdf())
    await click('Save anyway')
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === p)?.dirty, at(PDF))
    check('then it’s saved', server.files.get(PDF).toString('latin1') !== signedPdf())
    await close()
  })

  await part('quit', async () => {
    await openFile(MD)
    await openFile(DOCX)
    await reachable(false)
    await typeDocx('QUITEDIT ')
    await activate(MD)
    await typeMd('QUITEDIT ')
    const quit = () => page.evaluate(() => window.__fake.emit('menu', 'quit'))
    const asked = Date.now()
    await quit()
    await dialog().waitFor()
    const took = Date.now() - asked
    const text = await dialog().textContent()
    check('quitting says the changes are kept', text.includes('Quit before bbb has your changes?') && text.includes('Your changes to 2 files are kept on this computer and come back'), `${text} after ${took} ms`)
    check('with Quit and Cancel', JSON.stringify(await dialog().getByRole('button').allTextContents()) === JSON.stringify(['Cancel', 'Quit']))
    await picture('quit', '.dialog')
    await click('Cancel')
    check('Cancel doesn’t quit', (await page.evaluate(() => window.__remote.quit)) === 0)
    await quit()
    await dialog().waitFor()
    await click('Quit')
    await page.waitForFunction(() => window.__remote.quit === 1)
    const s = await stored()
    check('the edits are still stored', s.docs.length === 2 && s.edits.includes('QUITEDIT'))
    await nothingOf('After quitting', docx, s)
    server.online = true
    await crash(MD)
    await ready(MD)
    await activate(DOCX)
    await ready(DOCX)
    check('and come back at the next launch', (await content(MD)).includes('QUITEDIT') && (await content(DOCX)).includes('QUITEDIT'))
  })

  await part('autosave', async () => {
    await page.evaluate(() => sessionStorage.setItem('autosave', '1'))
    await crash()
    await openFile(MD)
    await reachable(false)
    await typeMd('AUTOEDIT ')
    await page.waitForFunction(() => /Couldn’t autosave/.test(document.querySelector('.autosave-chip')?.textContent ?? ''))
    const why = await page.locator('.autosave-chip').getAttribute('title')
    check('a failed autosave says why, without a code', /No route to host/.test(why) && !why.includes('__WRITAN'), why)
    await reachable(true)
    await page.waitForFunction((p) => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === p).dirty, at(MD))
    check('coming back online runs it at once', server.files.get(MD).toString().includes('AUTOEDIT'))
    // Recovered edits save themselves too, also in a tab nobody has looked at.
    await openFile(OTHER)
    await reachable(false)
    await typeMd('AUTOEDIT ')
    await activate(MD)
    await typeMd('SECONDEDIT ')
    await storedUntil((s) => s.docs.length === 2, 'the edits are stored')
    await crash(MD)
    await reachable(true)
    await page.waitForFunction((ps) => window.__workspace.useWorkspace.getState().tabs.filter((t) => ps.includes(t.path) && !t.dirty && !t.waiting).length === 2, [at(MD), at(OTHER)], { timeout: 15_000 }).catch(() => {})
    check('edits that come back after a crash are saved by themselves', server.files.get(MD).toString().includes('SECONDEDIT') && server.files.get(OTHER).toString().includes('AUTOEDIT'))
    await page.waitForTimeout(3000)
    check('no preview of a server’s file is stored', (await stored()).previews === 0)
    await page.evaluate(() => sessionStorage.removeItem('autosave'))
    await crash()
  })

  await part('copies', async () => {
    // Save As to this computer while edits are unsaved, a duplicate, and a copy that isn't a file.
    await openFile(MD)
    await typeMd('DUPEDIT ')
    await storedUntil((s) => s.docs.length === 1, 'the edit is stored')
    await page.evaluate(() => window.__workspace.useWorkspace.getState().duplicateTab())
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2)
    await typeMd('INCOPY ')
    let s = await storedUntil((s) => s.docs.length === 2 && s.edits.includes('INCOPY'), 'the duplicate is stored')
    await nothingOf('A duplicate', markdown, s)
    await page.evaluate((near) => window.__workspace.useWorkspace.getState().openUnsaved(new TextEncoder().encode('ZEBRA-QUARTZ-1187 converted'), 'converted.md', { near }), at(MD))
    await typeMd('INCONVERTED ')
    await page.waitForTimeout(2500)
    s = await stored()
    check('a copy of a server’s file that isn’t a file yet isn’t stored', !s.all.includes('INCONVERTED') && s.docs.length === 2)
  })
  check('nothing was ever written to the page’s storage in the clear', !written.length, JSON.stringify(written.slice(0, 5)))
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
