import assert from 'node:assert/strict'
import test from 'node:test'
import worker, { ReportDirectory } from '../src/index.js'
import { DatabaseSync } from 'node:sqlite'

function crc32(bytes) {
  let crc = 0xffffffff
  for (const byte of bytes) {
    crc ^= byte
    for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0)
  }
  return (crc ^ 0xffffffff) >>> 0
}

function part(length, write) {
  const out = Buffer.alloc(length)
  write(out)
  return out
}

function storedZip(entries) {
  const chunks = []
  const central = []
  let offset = 0
  for (const [name, data] of entries) {
    const fileName = Buffer.from(name)
    const body = Buffer.from(data)
    const crc = crc32(body)
    const local = part(30 + fileName.length, (out) => {
      out.writeUInt32LE(0x04034b50, 0)
      out.writeUInt32LE(20, 4)
      out.writeUInt32LE(crc, 14)
      out.writeUInt32LE(body.length, 18)
      out.writeUInt32LE(body.length, 22)
      out.writeUInt16LE(fileName.length, 26)
      fileName.copy(out, 30)
    })
    chunks.push(local, body)
    central.push(part(46 + fileName.length, (out) => {
      out.writeUInt32LE(0x02014b50, 0)
      out.writeUInt32LE(20, 4)
      out.writeUInt32LE(20, 6)
      out.writeUInt32LE(crc, 16)
      out.writeUInt32LE(body.length, 20)
      out.writeUInt32LE(body.length, 24)
      out.writeUInt16LE(fileName.length, 28)
      out.writeUInt32LE(offset, 42)
      fileName.copy(out, 46)
    }))
    offset += local.length + body.length
  }
  const directory = Buffer.concat(central)
  const end = part(22, (out) => {
    out.writeUInt32LE(0x06054b50, 0)
    out.writeUInt16LE(entries.size, 8)
    out.writeUInt16LE(entries.size, 10)
    out.writeUInt32LE(directory.length, 12)
    out.writeUInt32LE(offset, 16)
  })
  return new Uint8Array(Buffer.concat([...chunks, directory, end]))
}


function bucket() {
  const objects = new Map()
  return {
    objects,
    async put(key, body, init) {
      objects.set(key, { key, body, size: body.byteLength, uploaded: new Date(), ...init })
    },
    async get(key) {
      const obj = objects.get(key)
      return obj ? { body: obj.body, customMetadata: obj.customMetadata } : null
    },
    async delete(keys) {
      for (const key of Array.isArray(keys) ? keys : [keys]) objects.delete(key)
    },
    async list({ prefix = '', limit = 1000 }) {
      return { objects: [...objects.values()].filter((o) => o.key.startsWith(prefix)).slice(0, limit), truncated: false }
    },
  }
}

function directory() {
  return {
    posts: [],
    filings: [],
    async fetch(request) {
      const url = new URL(request.url)
      if (url.pathname === '/consume') {
        const { ip } = await request.json()
        this.posts.push(ip)
        return new Response(null, { status: this.posts.filter((x) => x === ip).length > 5 ? 429 : 204 })
      }
      if (url.pathname === '/file') {
        this.filings.push(await request.json())
        return Response.json({ duplicate: false, issueNumber: 42, issueUrl: 'https://github.com/elijahroizman/writan/issues/42', reportNumber: 7 })
      }
      if (url.pathname === '/sweep') {
        this.sweeps = (this.sweeps || 0) + 1
        return new Response(null, { status: 204 })
      }
      return new Response(null, { status: 404 })
    },
  }
}

function envWith(extra = {}) {
  const directoryObjects = new Map()
  const stub = directory()
  return {
    REPORTS_BUCKET: bucket(),
    ADMIN_TOKEN: 'secret',
    REPORT_DIRECTORY: {
      stub,
      idFromName: (name) => name,
      get: () => stub,
    },
    directoryObjects,
    ...extra,
  }
}

async function reportZip({ note = 'The table overlaps.', bytes = new TextEncoder().encode('document contents'), kind = 'docx', platform = 'windows', badHash = false, version = '1.2.3', metadataPadding = 0 } = {}) {
  const metadata = {
    schema: 1,
    purpose: 'rendering-report',
    fileName: 'broken.docx',
    kind,
    appVersion: version,
    platform,
    language: 'en-AU',
    documentBytes: bytes.length,
    note,
    screenshot: { file: 'screenshot.png', width: 100, height: 80, bytes: 8 },
  }
  if (badHash) metadata.documentSha256 = '0'.repeat(64)
  if (metadataPadding) metadata.padding = 'x'.repeat(metadataPadding)
  return storedZip(new Map([
    ['report.json', new TextEncoder().encode(JSON.stringify(metadata))],
    ['document.docx', bytes],
    ['screenshot.png', Uint8Array.from([137, 80, 78, 71, 13, 10, 26, 10, 1, 2, 3])],
  ]))
}

const post = (body, ip = '1.1.1.1') =>
  new Request('https://worker.test/reports', {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip', 'CF-Connecting-IP': ip, 'Content-Length': String(body.byteLength) },
    body,
  })

test('stores report files publicly by link and files the GitHub issue payload', async () => {
  const env = envWith()
  const zip = await reportZip()
  const res = await worker.fetch(post(zip), env)
  assert.equal(res.status, 201)
  const result = await res.json()
  assert.equal(result.issueUrl, 'https://github.com/elijahroizman/writan/issues/42')
  assert.equal(env.REPORTS_BUCKET.objects.size, 3)
  const filing = env.REPORT_DIRECTORY.get().filings[0]
  assert.equal(filing.appTitle, 'Word')
  assert.equal(filing.appLabel, 'word')
  assert.equal(filing.platformTitle, 'Windows')
  assert.equal(filing.platformLabel, 'windows')
  const order = ['## Writan version', '## OS', '## File size', "## Reporter's note", '## Screenshot', '\n## File\n']
  const positions = order.map((part) => filing.body.indexOf(part))
  assert.ok(positions.every((at) => at >= 0) && positions.every((at, i) => i === 0 || at > positions[i - 1]), 'body keeps the approved section order')
  assert.ok(filing.body.includes('The table overlaps.'))
  assert.ok(filing.body.includes('![Screenshot](https://worker.test/reports/'))
  assert.ok(!filing.body.includes('broken.docx'), 'public issue body does not need the file name')
})

test('a markdown fence in the public note cannot swallow the attachments', async () => {
  const env = envWith()
  const zip = await reportZip({ note: '```unclosed markdown' })
  const res = await worker.fetch(post(zip), env)
  assert.equal(res.status, 201)
  const body = env.REPORT_DIRECTORY.get().filings[0].body
  assert.ok(body.includes('````\n```unclosed markdown\n````\n\n## Screenshot'), body)
  assert.ok(body.includes('![Screenshot](https://worker.test/reports/'))
  assert.ok(body.includes('[Download the document](https://worker.test/reports/'))
})

test('rejects invalid zip reports and mismatched document hashes', async () => {
  const env = envWith()
  assert.equal((await worker.fetch(post(new Uint8Array([1, 2, 3, 4])), env)).status, 400)
  assert.equal((await worker.fetch(post(await reportZip({ badHash: true }), '3.3.3.3'), env)).status, 400)
  assert.equal(env.REPORTS_BUCKET.objects.size, 0)
})

test('rejects misleading versions and oversized metadata before filing', async () => {
  const env = envWith()
  const badVersion = await reportZip({ version: '1.0.0\n\n```' })
  assert.equal((await worker.fetch(post(badVersion, '4.4.4.4'), env)).status, 400)
  const padded = await reportZip({ metadataPadding: 70 * 1024 })
  assert.equal((await worker.fetch(post(padded, '5.5.5.5'), env)).status, 400)
  assert.equal(env.REPORTS_BUCKET.objects.size, 0)
})

test('public links serve screenshot, document and zip while admin list/delete stay protected', async () => {
  const env = envWith()
  await worker.fetch(post(await reportZip()), env)
  const key = [...env.REPORTS_BUCKET.objects.keys()].find((k) => k.endsWith('report.zip'))
  const id = key.split('/')[1]
  const shot = await worker.fetch(new Request(`https://worker.test/reports/${id}/screenshot`), env)
  assert.equal(shot.status, 200)
  assert.equal(shot.headers.get('Content-Type'), 'image/png')
  const doc = await worker.fetch(new Request(`https://worker.test/reports/${id}/document`), env)
  assert.equal(doc.status, 200)
  assert.match(doc.headers.get('Content-Disposition'), /broken\.docx/)
  const zip = await worker.fetch(new Request(`https://worker.test/reports/${id}`), env)
  assert.equal(zip.status, 200)
  assert.equal(zip.headers.get('Content-Type'), 'application/zip')

  assert.equal((await worker.fetch(new Request('https://worker.test/reports'), env)).status, 404)
  const auth = { Authorization: 'Bearer secret' }
  const list = await (await worker.fetch(new Request('https://worker.test/reports', { headers: auth }), env)).json()
  assert.equal(list.reports.length, 1)
  const del = await worker.fetch(new Request(`https://worker.test/reports/${id}`, { method: 'DELETE', headers: auth }), env)
  assert.equal(del.status, 200)
  assert.equal(env.REPORTS_BUCKET.objects.size, 0)
})

test('denies opaque CORS origins instead of answering null', async () => {
  const env = envWith()
  const opaque = await worker.fetch(new Request('https://worker.test/reports', { method: 'OPTIONS', headers: { Origin: 'null' } }), env)
  assert.equal(opaque.headers.get('Access-Control-Allow-Origin'), null)
  const pages = await worker.fetch(new Request('https://worker.test/reports', { method: 'OPTIONS', headers: { Origin: 'https://v1.writan.pages.dev' } }), env)
  assert.equal(pages.headers.get('Access-Control-Allow-Origin'), 'https://v1.writan.pages.dev')
})

test('stops counting an oversized streamed body without a truthful length', async () => {
  const env = envWith()
  const chunks = 45 * 1024 * 1024 + 1
  const stream = new ReadableStream({
    start(controller) {
      controller.enqueue(new Uint8Array(chunks))
      controller.close()
    },
  })
  const req = new Request('https://worker.test/reports', {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip', 'CF-Connecting-IP': '9.9.9.9', 'Content-Length': '4' },
    body: stream,
    duplex: 'half',
  })
  assert.equal((await worker.fetch(req, env)).status, 413)
  assert.equal(env.REPORTS_BUCKET.objects.size, 0)
})

test('scheduled deletion keeps report files under the thirty-day deadline', async () => {
  const env = envWith()
  const day = 24 * 60 * 60 * 1000
  const oldKey = 'reports/00000000-0000-4000-8000-0000000000aa/report.zip'
  const newKey = 'reports/00000000-0000-4000-8000-0000000000bb/report.zip'
  env.REPORTS_BUCKET.objects.set(oldKey, { key: oldKey, body: new Uint8Array(), size: 0, uploaded: new Date(Date.now() - 29 * day - 60_000) })
  env.REPORTS_BUCKET.objects.set(newKey, { key: newKey, body: new Uint8Array(), size: 0, uploaded: new Date(Date.now() - 28 * day) })
  await worker.scheduled({}, env, { waitUntil: (p) => p })
  assert.equal(env.REPORTS_BUCKET.objects.has(oldKey), false)
  assert.equal(env.REPORTS_BUCKET.objects.has(newKey), true)
  assert.equal(env.REPORT_DIRECTORY.get().sweeps, 1)
})

test('rate limits repeated posts from one network before reading more reports', async () => {
  const env = envWith()
  const zip = await reportZip()
  let last
  for (let i = 0; i < 6; i++) last = await worker.fetch(post(zip), env)
  assert.equal(last.status, 429)
  assert.equal((await worker.fetch(post(zip, '2.2.2.2'), env)).status, 201)
})


function sqlAdapter() {
  const db = new DatabaseSync(':memory:')
  return {
    exec(query, ...params) {
      if (!params.length && !query.trimStart().toUpperCase().startsWith('SELECT')) {
        db.exec(query)
        return { toArray: () => [] }
      }
      const stmt = db.prepare(query)
      if (query.trimStart().toUpperCase().startsWith('SELECT')) return { toArray: () => stmt.all(...params) }
      stmt.run(...params)
      return { toArray: () => [] }
    },
  }
}

function directoryHarness(answers = {}) {
  const calls = []
  const originalFetch = globalThis.fetch
  globalThis.fetch = async (url, init = {}) => {
    const path = new URL(url).pathname
    calls.push({ path, method: init.method || 'GET', body: init.body ? JSON.parse(init.body) : undefined })
    if (path.includes('/labels')) return new Response('{}', { status: 200 })
    if (path.endsWith('/comments')) return new Response('{}', { status: 201 })
    if (path.endsWith('/issues') && init.method === 'POST') {
      if (answers.delay) await new Promise((resolve) => setTimeout(resolve, answers.delay))
      return Response.json({ number: answers.nextIssue ?? 87, html_url: `https://github.com/elijahroizman/writan/issues/${answers.nextIssue ?? 87}` }, { status: 201 })
    }
    if (path.includes('/issues/')) {
      if (answers.state === 'missing') return new Response('{}', { status: 404 })
      return Response.json({ state: answers.state || 'open' })
    }
    return new Response('{}', { status: 200 })
  }
  const directory = new ReportDirectory({ storage: { sql: sqlAdapter() }, blockConcurrencyWhile: (fn) => fn() }, { GITHUB_TOKEN: 'token' })
  return { directory, calls, restore: () => { globalThis.fetch = originalFetch } }
}

const filing = (hash = 'a'.repeat(64)) => ({
  hash,
  appTitle: 'Word',
  appLabel: 'word',
  platformTitle: 'Windows',
  platformLabel: 'windows',
  body: 'body',
})

test('the directory creates the approved counter title and label set once', async () => {
  const { directory, calls, restore } = directoryHarness()
  try {
    const result = await directory.file(filing())
    const created = calls.find((c) => c.path.endsWith('/issues') && c.method === 'POST')
    assert.equal(result.reportNumber, 1)
    assert.equal(created.body.title, 'Render report 0001 · Word · Windows')
    assert.deepEqual(created.body.labels, ['render-report', 'needs-triage', 'word', 'windows'])
    assert.equal(created.body.body, 'body')
  } finally {
    restore()
  }
})

test('the directory comments on the open issue for the same document hash', async () => {
  const { directory, calls, restore } = directoryHarness()
  try {
    await directory.file(filing())
    const second = await directory.file(filing())
    assert.equal(second.duplicate, true)
    assert.equal(second.issueUrl, 'https://github.com/elijahroizman/writan/issues/87')
    assert.equal(calls.filter((c) => c.path.endsWith('/issues') && c.method === 'POST').length, 1)
    assert.equal(calls.filter((c) => c.path.endsWith('/comments') && c.method === 'POST').length, 1)
  } finally {
    restore()
  }
})

test('the directory opens a fresh issue when the prior duplicate target is closed', async () => {
  const first = directoryHarness({ state: 'open' })
  try {
    await first.directory.file(filing())
  } finally {
    first.restore()
  }
  const second = directoryHarness({ state: 'closed' })
  try {
    // The first object keeps its SQL state while the replacement fetch now says the issue is closed.
    const result = await first.directory.file(filing())
    assert.equal(result.duplicate, false)
    assert.equal(result.reportNumber, 2)
  } finally {
    second.restore()
  }
})

test('the directory opens a fresh issue when the prior duplicate target was deleted', async () => {
  const first = directoryHarness({ state: 'open' })
  try {
    await first.directory.file(filing())
  } finally {
    first.restore()
  }
  const second = directoryHarness({ state: 'missing' })
  try {
    const result = await first.directory.file(filing())
    assert.equal(result.duplicate, false)
    assert.equal(result.reportNumber, 2)
    assert.equal(second.calls.filter((c) => c.path.endsWith('/issues') && c.method === 'POST').length, 1)
  } finally {
    second.restore()
  }
})

test('queued filings cannot duplicate a first report while GitHub is slow', async () => {
  const { directory, calls, restore } = directoryHarness({ delay: 20 })
  try {
    const [first, second] = await Promise.all([directory.fileQueued(filing()), directory.fileQueued(filing())])
    assert.equal(first.duplicate, false)
    assert.equal(second.duplicate, true)
    assert.equal(calls.filter((c) => c.path.endsWith('/issues') && c.method === 'POST').length, 1)
  } finally {
    restore()
  }
})

test('the scheduled directory sweep removes reporter IPs after their rate-limit day', async () => {
  const { directory } = directoryHarness()
  const old = Date.now() - 25 * 60 * 60 * 1000
  directory.sql.exec('INSERT INTO rate_limits (ip, ts) VALUES (?, ?)', 'old.ip', old)
  directory.sql.exec('INSERT INTO rate_limits (ip, ts) VALUES (?, ?)', 'new.ip', Date.now())
  directory.sweepRateLimits()
  const rows = directory.sql.exec('SELECT ip FROM rate_limits').toArray()
  assert.deepEqual(rows.map((row) => row.ip), ['new.ip'])
})

test('the directory rate limit is five posts per address in a rolling day', async () => {
  const { directory } = directoryHarness()
  for (let i = 0; i < 5; i++) assert.equal(directory.consume('1.1.1.1'), true)
  assert.equal(directory.consume('1.1.1.1'), false)
  assert.equal(directory.consume('2.2.2.2'), true)
})
