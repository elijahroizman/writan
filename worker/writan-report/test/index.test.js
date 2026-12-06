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
    failDeletes: false,
    async delete(keys) {
      if (this.failDeletes) throw new Error('R2 delete failed')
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
  const reads = (query) => /^(SELECT|EXPLAIN)/.test(query.trimStart().toUpperCase())
  return {
    exec(query, ...params) {
      if (!params.length && !reads(query)) {
        db.exec(query)
        return { toArray: () => [] }
      }
      const stmt = db.prepare(query)
      if (reads(query)) return { toArray: () => stmt.all(...params) }
      stmt.run(...params)
      return { toArray: () => [] }
    },
  }
}

/**
 * A stand-in for Linear's GraphQL API. Issues are kept by the id the worker chooses. `state` is
 * what existing issues look like; `lose` makes issueCreate succeed but lose its answer; `refuse`
 * answers every call with a GraphQL error and `down` with a 500.
 */
function linearMock({ state = 'unstarted', label = true, refuse = false, down = false, lose = false, delay = 0, refuseCreate = false, partialCreate = false, nullCreate = false, nestedMissing = false, lookupDown = false, hidden = false, teamId = 'team-1', existingIds = [], closedIds = [] } = {}) {
  const calls = []
  const issues = []
  const original = globalThis.fetch
  globalThis.fetch = async (url, init = {}) => {
    assert.equal(url, 'https://api.linear.app/graphql')
    const { query, variables } = JSON.parse(init.body)
    calls.push({ query, variables, auth: init.headers.Authorization })
    const data = (value) => Response.json({ data: value })
    if (down) return new Response('{}', { status: 500 })
    if (refuse) return Response.json({ data: null, errors: [{ message: 'Argument Validation Error' }] }, { status: 400 })
    if (query.includes('teams(')) return data({ teams: { nodes: [{ id: teamId }] } })
    if (query.includes('issueLabels(')) return data({ issueLabels: { nodes: label ? [{ id: 'label-1', team: null }] : [] } })
    if (query.includes('issueLabelCreate')) return data({ issueLabelCreate: { issueLabel: { id: 'label-new' } } })
    if (query.includes('issueCreate')) {
      if (delay) await new Promise((resolve) => setTimeout(resolve, delay))
      if (refuseCreate || [...existingIds, ...issues.map((i) => i.id)].includes(variables.input.id)) {
        return Response.json({ data: null, errors: [{ message: 'Argument Validation Error' }] }, { status: 400 })
      }
      issues.push(variables.input)
      if (lose) throw new TypeError('fetch failed')
      if (nullCreate) return Response.json({ data: null, errors: [{ message: 'Internal error', path: ['issueCreate', 'issue', 'id'] }] })
      if (partialCreate) return Response.json({ data: { issueCreate: { issue: { id: variables.input.id } } }, errors: [{ message: 'Webhook delivery failed' }] })
      return data({ issueCreate: { issue: { id: variables.input.id } } })
    }
    if (query.includes('commentCreate')) return data({ commentCreate: { success: true } })
    if (query.includes('issue(')) {
      if (lookupDown) return Response.json({ data: null, errors: [{ message: 'Not found', path: ['issue'] }] }, { status: 500 })
      if (nestedMissing) return Response.json({ data: null, errors: [{ message: 'Entity not found: WorkflowState', path: ['issue', 'state'] }] }, { status: 400 })
      if (closedIds.includes(variables.id)) return data({ issue: { trashed: true, archivedAt: null, state: { type: 'unstarted' } } })
      const exists = !hidden && (issues.some((i) => i.id === variables.id) || existingIds.includes(variables.id) || state !== 'unstarted')
      if (state === 'missing' || !exists) return Response.json({ data: null, errors: [{ message: 'Entity not found: Issue' }] }, { status: 400 })
      if (state === 'trashed') return data({ issue: { trashed: true, archivedAt: null, state: { type: 'unstarted' } } })
      return data({ issue: { trashed: false, archivedAt: null, state: { type: state } } })
    }
    throw new Error(`unexpected Linear call: ${query}`)
  }
  const of = (word) => calls.filter((c) => c.query.includes(word))
  return { calls, issues, of, restore: () => (globalThis.fetch = original) }
}

function envWith(extra = {}) {
  const secrets = { LINEAR_API_KEY: 'lin_api_test', LINEAR_TEAM_KEY: 'WRI', IP_HASH_KEY: 'test-ip-key', ...extra }
  const directory = new ReportDirectory({ storage: { sql: sqlAdapter() }, blockConcurrencyWhile: (fn) => fn() }, secrets)
  return {
    REPORTS_BUCKET: bucket(),
    REPORT_DIRECTORY: { directory, idFromName: (name) => name, get: () => directory },
    ...secrets,
  }
}

async function reportZip({ note = 'The table overlaps.', bytes = new TextEncoder().encode('document contents'), kind = 'docx', platform = 'windows', badHash = false, version = '1.2.3', metadataPadding = 0, fileName = 'broken.docx' } = {}) {
  const metadata = {
    schema: 1,
    purpose: 'rendering-report',
    fileName,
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

const DAY = 24 * 60 * 60 * 1000
const count = (env, table) => Number(env.REPORT_DIRECTORY.directory.sql.exec(`SELECT COUNT(*) AS c FROM ${table}`).toArray()[0].c)
const linkOf = (markdown) => /\[Screenshot\]\((\S+?)\)/.exec(markdown)[1]

test('keeps retention in one thirty-day constant', () => {
  assert.equal(RETENTION_DAYS, 30)
})

test('files a new report as a Linear issue with private, expiring file links', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    const res = await worker.fetch(post(await reportZip()), env)
    assert.equal(res.status, 201)
    assert.deepEqual(await res.json(), { ok: true })
    assert.equal(env.REPORTS_BUCKET.objects.size, 2, 'document and screenshot')
    const [issue] = linear.issues
    assert.equal(issue.title, 'Rendering report 0001')
    assert.equal(issue.teamId, 'team-1')
    assert.match(issue.id, /^[0-9a-f-]{36}$/, 'the worker chooses the issue id')
    assert.deepEqual(issue.labelIds, ['label-1'])
    assert.ok(linear.calls.every((c) => c.auth === 'lin_api_test'))
    const order = ['**Writan version:** 1.2.3', '**OS:** Windows', '**File:** ` broken.docx ` (17 B)', "**Reporter's note:**", 'The table overlaps.', '[Screenshot](', '[Document](']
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

test('the same document again becomes a comment, with the same answer as a new report', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    const first = await worker.fetch(post(await reportZip()), env)
    const again = await worker.fetch(post(await reportZip({ note: 'Still broken on my Mac.', platform: 'macos' }), '2.2.2.2'), env)
    assert.equal(again.status, first.status)
    assert.deepEqual(await again.json(), await first.json(), 'a sender cannot tell whether the document was reported before')
    assert.equal(linear.issues.length, 1)
    const [comment] = linear.of('commentCreate')
    assert.equal(comment.variables.input.issueId, linear.issues[0].id)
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
      assert.equal(res.status, 201)
      assert.equal(linear.issues.length, 1)
      assert.equal(linear.issues[0].title, 'Rendering report 0002')
      assert.equal(linear.of('commentCreate').length, 0)
    })
  })
}

test('duplicates only join issues in the team reports go to now', async () => {
  const env = envWith()
  let first
  await withLinear({}, async (linear) => {
    await worker.fetch(post(await reportZip()), env)
    first = linear.issues[0].id
  })
  env.REPORT_DIRECTORY.directory.env.LINEAR_TEAM_KEY = 'NEW'
  await withLinear({ teamId: 'team-2', existingIds: [first] }, async (linear) => {
    await worker.fetch(post(await reportZip(), '2.2.2.2'), env)
    assert.equal(linear.of('commentCreate').length, 0, 'the old team’s open issue is left alone')
    assert.equal(linear.issues[0].teamId, 'team-2')
  })
})

test('the duplicate map is forgotten at retention', () =>
  withLinear({}, async () => {
    const env = envWith()
    await worker.fetch(post(await reportZip()), env)
    assert.equal(count(env, 'linear_issues'), 1)
    env.REPORT_DIRECTORY.directory.sweep(Date.now() + 30 * DAY)
    assert.equal(count(env, 'linear_issues'), 0)
  }))

test('queued filings cannot make two issues while Linear is slow', () =>
  withLinear({ delay: 20 }, async (linear) => {
    const env = envWith()
    const zip = await reportZip()
    const [a, b] = await Promise.all([worker.fetch(post(zip), env), worker.fetch(post(zip, '2.2.2.2'), env)])
    assert.deepEqual([a.status, b.status], [201, 201])
    assert.equal(linear.issues.length, 1)
    assert.equal(linear.of('commentCreate').length, 1)
  }))

test('a report Linear refuses leaves no files behind and gives the space back', async () => {
  for (const env of [envWith({ LINEAR_API_KEY: undefined }), envWith()]) {
    await withLinear({ refuse: true }, async () => {
      const res = await worker.fetch(post(await reportZip()), env)
      assert.equal(res.status, 502)
      assert.equal(env.REPORTS_BUCKET.objects.size, 0)
      assert.equal(count(env, 'files'), 0)
      assert.equal(count(env, 'linear_issues'), 0)
    })
  }
  const env = envWith()
  env.REPORTS_BUCKET.failPuts = true
  await withLinear({}, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 500)
    assert.equal(linear.issues.length, 0)
    assert.equal(count(env, 'files'), 0)
  })
})

test('when Linear may have taken the issue, its links keep working and a retry comments on it', async () => {
  const env = envWith()
  let created
  await withLinear({ lose: true }, async (linear) => {
    const res = await worker.fetch(post(await reportZip()), env)
    assert.equal(res.status, 502)
    created = linear.issues[0]
    assert.equal(env.REPORTS_BUCKET.objects.size, 2, 'the files of a possibly created issue stay')
    assert.equal((await worker.fetch(new Request(linkOf(created.description)), env)).status, 200)
  })
  await withLinear({}, async (linear) => {
    linear.issues.push(created)
    const res = await worker.fetch(post(await reportZip(), '2.2.2.2'), env)
    assert.equal(res.status, 201)
    assert.equal(linear.of('issueCreate').length, 0, 'no second issue')
    assert.equal(linear.of('commentCreate')[0].variables.input.issueId, created.id)
  })
})

test('a Linear outage before anything is sent deletes the files and frees their space', () =>
  withLinear({ down: true }, async () => {
    const env = envWith()
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 502)
    assert.equal(env.REPORTS_BUCKET.objects.size, 0)
    assert.equal(count(env, 'files'), 0)
  }))

test('a refused issue creation keeps the files, since Linear may hold them, and forgets cached ids', () =>
  withLinear({ refuseCreate: true }, async (linear) => {
    const env = envWith()
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 502)
    assert.equal(linear.of('issueCreate').length, 1)
    assert.equal(env.REPORTS_BUCKET.objects.size, 2)
    assert.equal(count(env, 'settings'), 0, 'team and label are looked up again next time')
  }))

test('an empty answer with an execution error after the create keeps the files and the id', async () => {
  const env = envWith()
  let firstId
  await withLinear({ nullCreate: true }, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 502)
    firstId = linear.issues[0].id
    assert.equal(env.REPORTS_BUCKET.objects.size, 2)
  })
  await withLinear({ existingIds: [firstId] }, async (linear) => {
    await worker.fetch(post(await reportZip(), '2.2.2.2'), env)
    assert.equal(linear.of('commentCreate')[0].variables.input.issueId, firstId)
  })
})

test('a pending issue Linear shows as closed gets a fresh issue with a new id', async () => {
  const env = envWith()
  let firstId
  await withLinear({ lose: true }, async (linear) => {
    await worker.fetch(post(await reportZip()), env)
    firstId = linear.issues[0].id
  })
  await withLinear({ closedIds: [firstId], existingIds: [firstId] }, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip(), '2.2.2.2'), env)).status, 201)
    assert.notEqual(linear.issues[0].id, firstId)
    assert.equal(linear.issues[0].title, 'Rendering report 0002')
  })
})

test('a confirmed retry starts the map entry’s thirty days again', async () => {
  const env = envWith()
  await withLinear({ lose: true }, async () => worker.fetch(post(await reportZip()), env))
  env.REPORT_DIRECTORY.directory.sql.exec('UPDATE linear_issues SET created_at = ?', Date.now() - 29 * DAY)
  await withLinear({}, async () => worker.fetch(post(await reportZip(), '2.2.2.2'), env))
  const [row] = env.REPORT_DIRECTORY.directory.sql.exec('SELECT confirmed, created_at FROM linear_issues').toArray()
  assert.equal(row.confirmed, 1)
  assert.ok(row.created_at > Date.now() - 60_000)
})

test('a server error saying not found leaves the duplicate map alone', async () => {
  const env = envWith()
  let firstId
  await withLinear({}, async (linear) => {
    await worker.fetch(post(await reportZip()), env)
    firstId = linear.issues[0].id
  })
  await withLinear({ lookupDown: true }, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip(), '2.2.2.2'), env)).status, 502)
    assert.equal(linear.of('issueCreate').length, 0)
  })
  await withLinear({ existingIds: [firstId] }, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip(), '3.3.3.3'), env)).status, 201)
    assert.equal(linear.of('commentCreate')[0].variables.input.issueId, firstId)
  })
})

test('a missing nested object is not read as a missing issue', async () => {
  const env = envWith()
  await withLinear({}, async () => worker.fetch(post(await reportZip()), env))
  await withLinear({ nestedMissing: true }, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip(), '2.2.2.2'), env)).status, 502)
    assert.equal(linear.of('issueCreate').length, 0, 'no duplicate issue')
    assert.equal(env.REPORTS_BUCKET.objects.size, 2, 'nothing was sent, so the second send’s files went')
  })
})

test('an issue answer with errors alongside data keeps the files', () =>
  withLinear({ partialCreate: true }, async () => {
    const env = envWith()
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 502)
    assert.equal(env.REPORTS_BUCKET.objects.size, 2)
    assert.equal(count(env, 'linear_issues'), 1)
  }))

test('a retry before the lost issue is visible asks again with the same id, never making two', async () => {
  const env = envWith()
  let firstId
  await withLinear({ lose: true }, async (linear) => {
    await worker.fetch(post(await reportZip()), env)
    firstId = linear.issues[0].id
  })
  // Linear created it, but it isn't readable yet.
  await withLinear({ hidden: true, existingIds: [firstId] }, async (linear) => {
    const res = await worker.fetch(post(await reportZip(), '2.2.2.2'), env)
    assert.equal(res.status, 502)
    assert.deepEqual(linear.of('issueCreate').map((c) => c.variables.input.id), [firstId], 'the same id, which Linear refuses as taken')
    assert.equal(linear.issues.length, 0)
    assert.equal(env.REPORTS_BUCKET.objects.size, 4, 'both sends keep their files')
  })
  await withLinear({ existingIds: [firstId] }, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip(), '3.3.3.3'), env)).status, 201)
    assert.equal(linear.of('commentCreate')[0].variables.input.issueId, firstId)
    assert.equal(linear.of('issueCreate').length, 0)
  })
})

test('an unconfirmed issue that never got made is created with its original id', async () => {
  const env = envWith()
  let firstId
  await withLinear({ lose: true }, async (linear) => {
    await worker.fetch(post(await reportZip()), env)
    firstId = linear.issues[0].id
  })
  await withLinear({}, async (linear) => {
    assert.equal((await worker.fetch(post(await reportZip(), '2.2.2.2'), env)).status, 201)
    assert.equal(linear.issues[0].id, firstId)
    assert.equal(linear.issues[0].title, 'Rendering report 0001')
  })
})

test('a failed delete keeps the space booked', () =>
  withLinear({ refuse: true }, async () => {
    const env = envWith()
    env.REPORTS_BUCKET.failDeletes = true
    assert.equal((await worker.fetch(post(await reportZip()), env)).status, 502)
    assert.equal(count(env, 'files'), 1)
  }))

test('Markdown in the note or file name cannot make links, mentions or images', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    await worker.fetch(post(await reportZip({ note: '```unclosed\n@someone [x](https://evil.test)', fileName: '@ann ![x](evil.test) `a`.docx' })), env)
    const { description } = linear.issues[0]
    assert.ok(description.includes('````\n```unclosed\n@someone [x](https://evil.test)\n````\n\n[Screenshot]('), description)
    assert.ok(description.includes('**File:** `` @ann ![x](evil.test) `a`.docx `` ('), description)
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
    const url = linkOf(linear.issues[0].description)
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

test('the hourly run deletes files at retention, and links stop working even if that fails', () =>
  withLinear({}, async (linear) => {
    const env = envWith()
    const dir = env.REPORT_DIRECTORY.directory
    await worker.fetch(post(await reportZip()), env)
    const url = linkOf(linear.issues[0].description)
    const key = /files\/([0-9a-f]{64})/.exec(url)[1]
    // Thirty days less half an hour later.
    dir.sql.exec('UPDATE files SET created_at = ?', Date.now() - 30 * DAY + 30 * 60_000)
    assert.equal((await worker.fetch(new Request(url), env)).status, 404, 'an expired link is dead before the cron runs')
    env.REPORTS_BUCKET.failDeletes = true
    await assert.rejects(worker.scheduled({}, env, { waitUntil: (p) => p }))
    assert.equal(count(env, 'files'), 1, 'still booked while its files exist')
    env.REPORTS_BUCKET.failDeletes = false
    await worker.scheduled({}, env, { waitUntil: (p) => p })
    assert.equal(count(env, 'files'), 0)
    assert.equal([...env.REPORTS_BUCKET.objects.keys()].some((k) => k.includes(key)), false)
  }))

test('rate limits five posts per network a day without storing the address', () =>
  withLinear({}, async () => {
    const env = envWith()
    const zip = await reportZip()
    let last
    for (let i = 0; i < 6; i++) last = await worker.fetch(post(zip, '203.0.113.9'), env)
    assert.equal(last.status, 429)
    assert.equal((await worker.fetch(post(zip, '2.2.2.2'), env)).status, 201)
    const rows = env.REPORT_DIRECTORY.directory.sql.exec('SELECT id, day FROM senders').toArray()
    assert.ok(rows.every((r) => /^[0-9a-f]{64}$/.test(r.id)))
    const stored = JSON.stringify(env.REPORT_DIRECTORY.directory.sql.exec('SELECT * FROM senders').toArray())
    assert.ok(!stored.includes('203.0.113.9'))
    env.REPORT_DIRECTORY.directory.sweep(Date.now() + DAY)
    assert.equal(count(env, 'senders'), 0, 'yesterday’s senders are swept')
  }))

test('the rate-limit check reads only its own rows', () => {
  const dir = envWith().REPORT_DIRECTORY.directory
  const plan = dir.sql.exec("EXPLAIN QUERY PLAN SELECT COUNT(*) AS c FROM senders WHERE id = 'x'").toArray()
  assert.ok(plan.some((row) => /USING (COVERING )?INDEX senders_by_id/.test(row.detail)), JSON.stringify(plan))
})

test('guessed file links cost no R2 operations', () =>
  withLinear({}, async () => {
    const env = envWith()
    for (let i = 0; i < 20; i++) {
      const res = await worker.fetch(new Request(`https://worker.test/files/${i.toString(16).padStart(64, '0')}/document`), env)
      assert.equal(res.status, 404)
    }
    assert.deepEqual(env.REPORTS_BUCKET.ops, [])
  }))

test('stops at 100 R2 bookings a day across all networks, and failures do not refund them', () =>
  withLinear({ refuse: true }, async () => {
    const env = envWith()
    const dir = env.REPORT_DIRECTORY.directory
    for (let i = 0; i < 99; i++) assert.equal(dir.reserve(i.toString(16).padStart(64, 'a'), 1000), true)
    // The 100th fails at Linear; its files are deleted but its booking still counts.
    assert.equal((await worker.fetch(post(await reportZip(), '6.6.6.6'), env)).status, 502)
    const res = await worker.fetch(post(await reportZip(), '7.7.7.7'), env)
    assert.equal(res.status, 503)
    assert.equal(dir.reserve('f'.repeat(64), 1000, Date.now() + DAY + 1), true, 'a day later there is room again')
  }))

test('never stores more than 5 GB at once', () => {
  const dir = envWith().REPORT_DIRECTORY.directory
  const gb = 1024 * 1024 * 1024
  const now = Date.now() - 2 * DAY
  for (let i = 0; i < 4; i++) assert.equal(dir.reserve(String(i).repeat(64), gb, now), true)
  assert.equal(dir.reserve('a'.repeat(64), gb + 1), false)
  assert.equal(dir.reserve('a'.repeat(64), gb), true)
  assert.equal(dir.reserve('b'.repeat(64), 1), false, 'full until files are really deleted')
  dir.forget(['0'.repeat(64)])
  assert.equal(dir.reserve('b'.repeat(64), 1), true)
})

test('cleanup stops when the directory cannot forget deleted files', async () => {
  const env = envWith()
  const dir = env.REPORT_DIRECTORY.directory
  dir.reserve('a'.repeat(64), 10, Date.now() - 31 * DAY)
  const fetch = dir.fetch.bind(dir)
  let expiredCalls = 0
  dir.fetch = async (request) => {
    const path = new URL(request.url).pathname
    if (path === '/expired') expiredCalls++
    if (path === '/forget') return new Response(null, { status: 500 })
    return fetch(request)
  }
  await assert.rejects(worker.scheduled({}, env, { waitUntil: (p) => p }))
  assert.equal(expiredCalls, 1)
})

test('caches stored byte total in memory across reserve and forget without per-call SUM scans', () => {
  const db = new DatabaseSync(':memory:')
  let sumScans = 0
  const sql = {
    exec(query, ...params) {
      if (/SUM\(bytes\)/i.test(query)) sumScans++
      const reads = /^(SELECT|EXPLAIN)/.test(query.trimStart().toUpperCase())
      if (!params.length && !reads) {
        db.exec(query)
        return { toArray: () => [] }
      }
      const stmt = db.prepare(query)
      if (reads) return { toArray: () => stmt.all(...params) }
      stmt.run(...params)
      return { toArray: () => [] }
    },
  }
  const makeDir = () => new ReportDirectory({ storage: { sql }, blockConcurrencyWhile: (fn) => fn() }, {})
  const dir = makeDir()
  const now = Date.now()
  assert.equal(dir.reserve('1'.repeat(64), 1000, now), true)
  assert.equal(dir.reserve('2'.repeat(64), 2500, now), true)
  assert.equal(dir.reserve('3'.repeat(64), 500, now), true)
  assert.equal(sumScans, 1, 'SUM(bytes) runs only once to initialize the cache')
  assert.equal(dir.storedTotal(), 4000)

  // Duplicate/missing forget calls do not drift the cached byte counter.
  dir.forget(['2'.repeat(64), '2'.repeat(64), '9'.repeat(64)])
  assert.equal(dir.storedTotal(), 1500)

  // A freshly constructed DO instance lazily reloads the exact total from SQLite.
  const reloaded = makeDir()
  assert.equal(reloaded.storedTotal(), 1500)
  assert.equal(sumScans, 2)
})
