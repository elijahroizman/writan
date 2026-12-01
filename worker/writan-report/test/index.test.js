import assert from 'node:assert/strict'
import test from 'node:test'
import worker, { ReportDirectory, RETENTION_DAYS } from '../src/index.js'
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
    failPuts: false,
    ops: [],
    async put(key, body, init) {
      this.ops.push(['put', key])
      if (this.failPuts) throw new Error('R2 is down')
      objects.set(key, { key, body, size: body.byteLength, uploaded: new Date(), ...init })
    },
    async get(key) {
      this.ops.push(['get', key])
      const obj = objects.get(key)
      return obj ? { body: obj.body, customMetadata: obj.customMetadata } : null
    },
    async delete(keys) {
      for (const key of Array.isArray(keys) ? keys : [keys]) objects.delete(key)
    },
    async list({ prefix = '', limit = 1000 }) {
      this.ops.push(['list', prefix])
      return { objects: [...objects.values()].filter((o) => o.key.startsWith(prefix)).slice(0, limit), truncated: false }
    },
  }
}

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

/** A stand-in for Linear's GraphQL API. `state` is what an existing issue looks like. */
function linearMock({ state = 'unstarted', label = true, fail = false, delay = 0 } = {}) {
  const calls = []
  const issues = []
  const original = globalThis.fetch
  globalThis.fetch = async (url, init = {}) => {
    assert.equal(url, 'https://api.linear.app/graphql')
    const { query, variables } = JSON.parse(init.body)
    calls.push({ query, variables, auth: init.headers.Authorization })
    const data = (value) => Response.json({ data: value })
    if (fail) return new Response('{}', { status: 500 })
    if (query.includes('teams(')) return data({ teams: { nodes: [{ id: 'team-1' }] } })
    if (query.includes('issueLabels(')) return data({ issueLabels: { nodes: label ? [{ id: 'label-1', team: null }] : [] } })
    if (query.includes('issueLabelCreate')) return data({ issueLabelCreate: { issueLabel: { id: 'label-new' } } })
    if (query.includes('issueCreate')) {
      if (delay) await new Promise((resolve) => setTimeout(resolve, delay))
      issues.push(variables.input)
      return data({ issueCreate: { issue: { id: `issue-${issues.length}` } } })
    }
    if (query.includes('commentCreate')) return data({ commentCreate: { success: true } })
    if (query.includes('issue(')) {
      if (state === 'missing') return Response.json({ data: null, errors: [{ message: 'Entity not found: Issue' }] }, { status: 400 })
      if (state === 'trashed') return data({ issue: { trashed: true, archivedAt: null, state: { type: 'unstarted' } } })
      return data({ issue: { trashed: false, archivedAt: null, state: { type: state } } })
    }
    throw new Error(`unexpected Linear call: ${query}`)
  }
  const of = (word) => calls.filter((c) => c.query.includes(word))
  return { calls, issues, of, restore: () => (globalThis.fetch = original) }
}

function envWith(extra = {}) {
  const secrets = { LINEAR_API_KEY: 'lin_api_test', LINEAR_TEAM_KEY: 'WRI', ...extra }
  const directory = new ReportDirectory({ storage: { sql: sqlAdapter() }, blockConcurrencyWhile: (fn) => fn() }, secrets)
  return {
    REPORTS_BUCKET: bucket(),
    REPORT_DIRECTORY: { directory, idFromName: (name) => name, get: () => directory },
    ...secrets,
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

async function withLinear(options, run) {
  const mock = linearMock(options)
  try {
    return await run(mock)
  } finally {
    mock.restore()
  }
}

test('keeps retention in one thirty-day constant', () => {
  assert.equal(RETENTION_DAYS, 30)
})

test('files a new report as a Linear issue with private, expiring file links', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    const res = await worker.fetch(post(await reportZip()), env)
    assert.equal(res.status, 201)
    assert.deepEqual(await res.json(), { number: 1, duplicate: false })
    assert.equal(env.REPORTS_BUCKET.objects.size, 2, 'document and screenshot')
    const [issue] = linear.issues
    assert.equal(issue.title, 'Rendering report 0001 · Word · Windows')
    assert.equal(issue.teamId, 'team-1')
    assert.deepEqual(issue.labelIds, ['label-1'])
    assert.ok(linear.calls.every((c) => c.auth === 'lin_api_test'))
    const order = ['**Writan version:** 1.2.3', '**OS:** Windows', '**File:** broken.docx (17 B)', "**Reporter's note:**", 'The table overlaps.', '[Screenshot](', '[Document](']
    const positions = order.map((part) => issue.description.indexOf(part))
    assert.ok(positions.every((at, i) => at >= 0 && (i === 0 || at > positions[i - 1])), issue.description)
    const links = [...issue.description.matchAll(/\((https:\/\/worker\.test\/files\/([0-9a-f]{64})\/(screenshot\.png|document))\)/g)]
    assert.equal(links.length, 2)
    assert.equal(links[0][2], links[1][2], 'both links share one random key')
    assert.match(issue.description, /Both are deleted on \d{4}-\d{2}-\d{2}\./)
    assert.ok(!issue.description.includes('!['), 'no embedded image for Linear to copy')
  }))

test('looks up the team and label once and creates the label if it is missing', () =>
  withLinear({ label: false }, async (linear) => {
    const env = envWith()
    await worker.fetch(post(await reportZip()), env)
    await worker.fetch(post(await reportZip({ bytes: new TextEncoder().encode('second') }), '2.2.2.2'), env)
    assert.equal(linear.of('teams(').length, 1)
    assert.equal(linear.of('issueLabelCreate').length, 1)
    assert.equal(linear.of('issueLabelCreate')[0].variables.input.name, 'Rendering report')
    assert.deepEqual(linear.issues.map((i) => i.labelIds), [['label-new'], ['label-new']])
  }))

test('the same document again becomes a comment with its own screenshot on the open issue', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    await worker.fetch(post(await reportZip()), env)
    const again = await worker.fetch(post(await reportZip({ note: 'Still broken on my Mac.', platform: 'macos' }), '2.2.2.2'), env)
    assert.deepEqual(await again.json(), { number: 1, duplicate: true })
    assert.equal(linear.issues.length, 1)
    const [comment] = linear.of('commentCreate')
    assert.equal(comment.variables.input.issueId, 'issue-1')
    assert.ok(comment.variables.input.body.startsWith('**Reported again.**'))
    assert.ok(comment.variables.input.body.includes('**OS:** macOS'))
    assert.ok(comment.variables.input.body.includes('Still broken on my Mac.'))
    assert.equal(env.REPORTS_BUCKET.objects.size, 4, 'each send keeps its own screenshot and file')
  }))

for (const state of ['completed', 'canceled', 'trashed', 'missing']) {
  test(`a ${state} issue makes the same document a fresh issue`, async () => {
    const env = envWith()
    await withLinear({}, async () => worker.fetch(post(await reportZip()), env))
    await withLinear({ state }, async (linear) => {
      const res = await worker.fetch(post(await reportZip(), '2.2.2.2'), env)
      assert.deepEqual(await res.json(), { number: 2, duplicate: false })
      assert.equal(linear.issues.length, 1)
      assert.equal(linear.of('commentCreate').length, 0)
    })
  })
}

test('queued filings cannot make two issues while Linear is slow', () =>
  withLinear({ delay: 20 }, async (linear) => {
    const env = envWith()
    const zip = await reportZip()
    const [a, b] = await Promise.all([worker.fetch(post(zip), env), worker.fetch(post(zip, '2.2.2.2'), env)])
    assert.deepEqual([(await a.json()).duplicate, (await b.json()).duplicate].sort(), [false, true])
    assert.equal(linear.issues.length, 1)
    assert.equal(linear.of('commentCreate').length, 1)
  }))

test('a report Linear cannot take leaves no files behind', async () => {
  for (const env of [envWith({ LINEAR_API_KEY: undefined }), envWith()]) {
    await withLinear({ fail: true }, async () => {
      const res = await worker.fetch(post(await reportZip()), env)
      assert.equal(res.status, 502)
      assert.equal(env.REPORTS_BUCKET.objects.size, 0)
    })
  }
  const env = envWith()
  env.REPORTS_BUCKET.failPuts = true
  await withLinear({}, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 500)
    assert.equal(linear.issues.length, 0)
  })
})

test('a Markdown fence in the note cannot swallow the links', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    await worker.fetch(post(await reportZip({ note: '```unclosed\n@someone [x](https://evil.test)' })), env)
    const { description } = linear.issues[0]
    assert.ok(description.includes('````\n```unclosed\n@someone [x](https://evil.test)\n````\n\n[Screenshot]('), description)
  }))

test('rejects invalid zips, mismatched hashes, misleading versions and oversized metadata', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    assert.equal((await worker.fetch(post(new Uint8Array([1, 2, 3, 4])), env)).status, 400)
    assert.equal((await worker.fetch(post(await reportZip({ badHash: true }), '3.3.3.3'), env)).status, 400)
    assert.equal((await worker.fetch(post(await reportZip({ version: '1.0.0\n\n```' }), '4.4.4.4'), env)).status, 400)
    assert.equal((await worker.fetch(post(await reportZip({ metadataPadding: 70 * 1024 }), '5.5.5.5'), env)).status, 400)
    assert.equal(env.REPORTS_BUCKET.objects.size, 0)
    assert.equal(linear.calls.length, 0)
  }))

test('serves a report file only at its random link, never listing or answering other origins', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    await worker.fetch(post(await reportZip()), env)
    const url = /\[Screenshot\]\((\S+?)\)/.exec(linear.issues[0].description)[1]
    const shot = await worker.fetch(new Request(url, { headers: { Origin: 'https://writan.pages.dev' } }), env)
    assert.equal(shot.status, 200)
    assert.equal(shot.headers.get('Content-Type'), 'image/png')
    assert.equal(shot.headers.get('Access-Control-Allow-Origin'), null)
    assert.match(shot.headers.get('Content-Security-Policy'), /sandbox/)
    const doc = await worker.fetch(new Request(url.replace('screenshot.png', 'document')), env)
    assert.match(doc.headers.get('Content-Disposition'), /attachment; filename="broken\.docx"/)
    assert.equal(await doc.text(), 'document contents')
    const wrong = url.replace(/[0-9a-f]{64}/, 'f'.repeat(64))
    assert.equal((await worker.fetch(new Request(wrong), env)).status, 404)
    assert.equal((await worker.fetch(new Request(url, { method: 'DELETE' }), env)).status, 404)
    for (const path of ['/reports', '/files', '/files/abc/document', '/admin']) {
      assert.equal((await worker.fetch(new Request(`https://worker.test${path}`), env)).status, 404, path)
    }
  }))

test('denies opaque CORS origins instead of answering null', async () => {
  const env = envWith()
  const opaque = await worker.fetch(new Request('https://worker.test/reports', { method: 'OPTIONS', headers: { Origin: 'null' } }), env)
  assert.equal(opaque.headers.get('Access-Control-Allow-Origin'), null)
  const pages = await worker.fetch(new Request('https://worker.test/reports', { method: 'OPTIONS', headers: { Origin: 'https://v1.writan.pages.dev' } }), env)
  assert.equal(pages.headers.get('Access-Control-Allow-Origin'), 'https://v1.writan.pages.dev')
})

test('stops counting an oversized streamed body without a truthful length', async () => {
  const env = envWith()
  const stream = new ReadableStream({
    start(controller) {
      controller.enqueue(new Uint8Array(45 * 1024 * 1024 + 1))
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

test('the hourly run deletes files before thirty days and sweeps rate-limit addresses', async () => {
  const env = envWith()
  const day = 24 * 60 * 60 * 1000
  const file = (name, age) => {
    const key = `reports/${name.repeat(64)}/screenshot.png`
    env.REPORTS_BUCKET.objects.set(key, { key, body: new Uint8Array(), size: 0, uploaded: new Date(Date.now() - age) })
    return key
  }
  const old = file('a', 30 * day - 30 * 60_000)
  const recent = file('b', 28 * day)
  const dir = env.REPORT_DIRECTORY.directory
  dir.sql.exec('INSERT INTO rate_limits (ip, ts) VALUES (?, ?)', 'old.ip', Date.now() - 25 * 60 * 60 * 1000)
  dir.sql.exec('INSERT INTO rate_limits (ip, ts) VALUES (?, ?)', 'new.ip', Date.now())
  await worker.scheduled({}, env, { waitUntil: (p) => p })
  assert.equal(env.REPORTS_BUCKET.objects.has(old), false)
  assert.equal(env.REPORTS_BUCKET.objects.has(recent), true)
  assert.deepEqual(dir.sql.exec('SELECT ip FROM rate_limits').toArray().map((row) => row.ip), ['new.ip'])
})

test('rate limits five posts per network in a day before reading the body', () =>
  withLinear({}, async () => {
    const env = envWith()
    const zip = await reportZip()
    let last
    for (let i = 0; i < 6; i++) last = await worker.fetch(post(zip), env)
    assert.equal(last.status, 429)
    assert.equal((await worker.fetch(post(zip, '2.2.2.2'), env)).status, 201)
  }))

test('guessed file links cost no R2 operations', () =>
  withLinear({}, async () => {
    const env = envWith()
    for (let i = 0; i < 20; i++) {
      const res = await worker.fetch(new Request(`https://worker.test/files/${i.toString(16).padStart(64, '0')}/document`), env)
      assert.equal(res.status, 404)
    }
    assert.deepEqual(env.REPORTS_BUCKET.ops, [])
  }))

test('stops storing at 100 reports a day across all networks', () =>
  withLinear({}, async () => {
    const env = envWith()
    const dir = env.REPORT_DIRECTORY.directory
    for (let i = 0; i < 100; i++) assert.equal(dir.reserve(i.toString(16).padStart(64, 'a'), 1000), true)
    const res = await worker.fetch(post(await reportZip(), '7.7.7.7'), env)
    assert.equal(res.status, 503)
    assert.equal(env.REPORTS_BUCKET.objects.size, 0)
    // A day later there is room again.
    assert.equal(dir.reserve('f'.repeat(64), 1000, Date.now() + 24 * 60 * 60 * 1000 + 1), true)
  }))

test('never stores more than 5 GB at once', () => {
  const dir = envWith().REPORT_DIRECTORY.directory
  const gb = 1024 * 1024 * 1024
  const now = Date.now() - 2 * 24 * 60 * 60 * 1000
  for (let i = 0; i < 4; i++) assert.equal(dir.reserve(String(i).repeat(64), gb, now), true)
  assert.equal(dir.reserve('a'.repeat(64), gb + 1), false)
  assert.equal(dir.reserve('a'.repeat(64), gb), true)
  // Retention frees the budget along with the files.
  assert.equal(dir.reserve('b'.repeat(64), 1, now + 30 * 24 * 60 * 60 * 1000), true)
  assert.deepEqual(dir.sql.exec('SELECT key FROM files ORDER BY key').toArray().map((r) => r.key[0]), ['a', 'b'], 'the four old gigabytes are forgotten')
})

test('a failed filing gives its storage back', () =>
  withLinear({ fail: true }, async () => {
    const env = envWith()
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 502)
    assert.equal(env.REPORT_DIRECTORY.directory.sql.exec('SELECT COUNT(*) AS c FROM files').toArray()[0].c, 0)
  }))
