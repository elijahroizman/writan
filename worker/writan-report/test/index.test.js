import assert from 'node:assert/strict'
import test from 'node:test'
import worker from '../src/index.js'

function bucket() {
  const objects = new Map()
  return {
    objects,
    async put(key, body, init) {
      objects.set(key, { key, body, size: body.byteLength, uploaded: new Date(), ...init })
    },
    async get(key) {
      const obj = objects.get(key)
      return obj ? { body: obj.body } : null
    },
    async delete(keys) {
      for (const key of Array.isArray(keys) ? keys : [keys]) objects.delete(key)
    },
    async list({ prefix = '', limit = 1000 }) {
      return { objects: [...objects.values()].filter((o) => o.key.startsWith(prefix)).slice(0, limit), truncated: false }
    },
  }
}
const envWith = (extra = {}) => ({ REPORTS_BUCKET: bucket(), ADMIN_TOKEN: 'secret', ...extra })
const post = (body = new Uint8Array([0x50, 0x4b, 3, 4, 1]), ip = '1.1.1.1') =>
  new Request('https://worker.test/reports', {
    method: 'POST',
    headers: { 'Content-Type': 'application/zip', 'CF-Connecting-IP': ip, 'Content-Length': String(body.byteLength) },
    body,
  })

test('stores a zip report privately and returns its id', async () => {
  const env = envWith()
  const res = await worker.fetch(post(), env)
  assert.equal(res.status, 201)
  const { id } = await res.json()
  assert.match(id, /^[0-9a-f-]{36}$/)
  assert.equal(env.REPORTS_BUCKET.objects.size, 1)
  const obj = [...env.REPORTS_BUCKET.objects.values()][0]
  assert.equal(obj.httpMetadata.contentType, 'application/zip')
  assert.equal(obj.customMetadata.bytes, '5')
  assert.ok(!JSON.stringify(obj.customMetadata).includes('1.1.1.1'), 'IP is not report metadata')
})

test('rejects non-zip and unauthenticated admin reads', async () => {
  const env = envWith()
  assert.equal((await worker.fetch(post(new Uint8Array([1, 2, 3, 4])), env)).status, 400)
  assert.equal((await worker.fetch(new Request('https://worker.test/reports'), env)).status, 404)
})

test('admin token lists, downloads and deletes reports', async () => {
  const env = envWith()
  const { id } = await (await worker.fetch(post(), env)).json()
  const auth = { Authorization: 'Bearer secret' }
  const list = await (await worker.fetch(new Request('https://worker.test/reports', { headers: auth }), env)).json()
  assert.equal(list.reports.length, 1)
  const got = await worker.fetch(new Request(`https://worker.test/reports/${id}`, { headers: auth }), env)
  assert.equal(got.status, 200)
  assert.equal(got.headers.get('Content-Type'), 'application/zip')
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

test('scheduled deletion keeps reports under the public thirty-day deadline', async () => {
  const env = envWith()
  const day = 24 * 60 * 60 * 1000
  const oldKey = 'reports/00000000-0000-4000-8000-0000000000aa.zip'
  const newKey = 'reports/00000000-0000-4000-8000-0000000000bb.zip'
  env.REPORTS_BUCKET.objects.set(oldKey, { key: oldKey, body: new Uint8Array(), size: 0, uploaded: new Date(Date.now() - 29 * day - 60_000) })
  env.REPORTS_BUCKET.objects.set(newKey, { key: newKey, body: new Uint8Array(), size: 0, uploaded: new Date(Date.now() - 28 * day) })
  await worker.scheduled({}, env, { waitUntil: (p) => p })
  assert.equal(env.REPORTS_BUCKET.objects.has(oldKey), false)
  assert.equal(env.REPORTS_BUCKET.objects.has(newKey), true)
})

test('rate limits repeated posts from one network', async () => {
  const env = envWith()
  let last
  for (let i = 0; i < 11; i++) last = await worker.fetch(post(), env)
  assert.equal(last.status, 429)
  assert.equal((await worker.fetch(post(undefined, '2.2.2.2'), env)).status, 201)
})
