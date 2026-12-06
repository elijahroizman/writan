// Receives explicitly consented rendering reports and files them in Writan's private Linear
// workspace. Unlike the join worker this one handles document content, so uploads are capped,
// validated and rate limited, the files live in a private R2 bucket behind unguessable links,
// and they are deleted after RETENTION_DAYS. The Linear issue keeps the note and details.

/** How long report files are kept. The app's dialog and PRIVACY.md say the same. */
export const RETENTION_DAYS = 30
const DAY_MS = 24 * 60 * 60 * 1000
// The cron runs hourly, so deleting an hour early keeps the "deleted after 30 days" promise even
// for a report stored just after a run.
const CRON_INTERVAL_MS = 60 * 60 * 1000
const EXPIRE_AFTER_MS = RETENTION_DAYS * DAY_MS - CRON_INTERVAL_MS

const MAX_BODY_BYTES = 45 * 1024 * 1024
const MAX_POSTS_PER_IP = 5
const MAX_NOTE_CHARS = 1000
const MAX_DOCUMENT_BYTES = 35 * 1024 * 1024
const MAX_METADATA_BYTES = 64 * 1024
// R2 bills only past its free tier (10 GB-month of storage, 1M Class A and 10M Class B
// operations a month). These caps keep the bucket well inside it whatever anyone sends:
// stored files never pass 5 GB, and at most 100 reports a day means about 6,000 writes a month.
// File links read a fixed key and only after the directory knows it, so guessing links costs
// no R2 operations at all.
const MAX_STORED_BYTES = 5 * 1024 * 1024 * 1024
const MAX_REPORTS_PER_DAY = 100
const LINEAR_API = 'https://api.linear.app/graphql'
const LINEAR_LABEL = 'Rendering report'

function cors(request) {
  const origin = request.headers.get('Origin') || ''
  const allowed =
    origin === 'https://writan.pages.dev' ||
    origin.endsWith('.writan.pages.dev') ||
    /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin)
  const headers = {
    'Access-Control-Allow-Methods': 'POST, OPTIONS',
    'Access-Control-Allow-Headers': 'Content-Type',
    'Access-Control-Max-Age': '86400',
    Vary: 'Origin',
  }
  // An omitted ACAO header denies the response to a browser caller. Never use the literal
  // string "null": it is a valid opaque origin and would allow sandboxed pages instead.
  if (allowed) headers['Access-Control-Allow-Origin'] = origin
  return headers
}

function reply(request, body, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ...cors(request) },
  })
}

function ipOf(request) {
  return request.headers.get('CF-Connecting-IP') || 'unknown'
}

function validZipPrefix(bytes) {
  return bytes.byteLength >= 4 && bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 0x03 && bytes[3] === 0x04
}

async function readCappedBody(request) {
  const length = Number(request.headers.get('Content-Length') || 0)
  if (length > MAX_BODY_BYTES) return { tooLarge: true, bytes: null }
  if (!request.body) return { tooLarge: false, bytes: new Uint8Array(0) }
  const reader = request.body.getReader()
  const chunks = []
  let total = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    total += value.byteLength
    if (total > MAX_BODY_BYTES) {
      await reader.cancel().catch(() => {})
      return { tooLarge: true, bytes: null }
    }
    chunks.push(value)
  }
  const bytes = new Uint8Array(total)
  let at = 0
  for (const chunk of chunks) {
    bytes.set(chunk, at)
    at += chunk.byteLength
  }
  return { tooLarge: false, bytes }
}

const u16 = (view, at) => view.getUint16(at, true)
const u32 = (view, at) => view.getUint32(at, true)

/** Reads the uncompressed zip the app sends. Central-directory parsing keeps this honest. */
function unzipStore(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let eocd = -1
  const first = Math.max(0, bytes.byteLength - 65557)
  for (let at = bytes.byteLength - 22; at >= first; at--) {
    if (u32(view, at) === 0x06054b50) {
      eocd = at
      break
    }
  }
  if (eocd < 0) throw new Error('The report zip is incomplete.')
  const count = u16(view, eocd + 10)
  let at = u32(view, eocd + 16)
  const entries = new Map()
  for (let i = 0; i < count; i++) {
    if (at + 46 > bytes.byteLength || u32(view, at) !== 0x02014b50) throw new Error('The report zip is invalid.')
    const compression = u16(view, at + 10)
    const compressed = u32(view, at + 20)
    const nameLength = u16(view, at + 28)
    const extraLength = u16(view, at + 30)
    const commentLength = u16(view, at + 32)
    const local = u32(view, at + 42)
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + nameLength))
    if (compression !== 0) throw new Error('The report zip must use stored bytes.')
    if (local + 30 > bytes.byteLength || u32(view, local) !== 0x04034b50) throw new Error('The report zip is invalid.')
    const localName = u16(view, local + 26)
    const localExtra = u16(view, local + 28)
    const start = local + 30 + localName + localExtra
    if (start + compressed > bytes.byteLength) throw new Error('The report zip is incomplete.')
    entries.set(name, bytes.subarray(start, start + compressed))
    at += 46 + nameLength + extraLength + commentLength
  }
  return entries
}

function png(bytes) {
  const magic = [137, 80, 78, 71, 13, 10, 26, 10]
  return bytes.byteLength >= magic.length && magic.every((byte, i) => bytes[i] === byte)
}

const hex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('')

async function sha256(bytes) {
  return hex(new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)))
}

function cleanFileName(name) {
  return String(name || 'document').replace(/[\\/"\r\n]/g, '_').slice(0, 120) || 'document'
}

function appOf(kind, extension) {
  const value = `${kind}/${extension}`.toLowerCase()
  if (/(docx|doc|odt|rtf)/.test(value)) return 'Word'
  if (/(pptx|ppt|odp)/.test(value)) return 'PowerPoint'
  if (/(xlsx|xls|ods|csv)/.test(value)) return 'Excel'
  if (/(pdf)/.test(value)) return 'PDF'
  return 'Markdown'
}

function osOf(platform) {
  if (platform === 'macos') return 'macOS'
  if (platform === 'windows') return 'Windows'
  if (platform === 'linux') return 'Linux'
  return 'Browser'
}

async function parseReport(bytes) {
  if (!validZipPrefix(bytes)) throw new Error('Expected a zip report.')
  const entries = unzipStore(bytes)
  const metaBytes = entries.get('report.json')
  const screenshot = entries.get('screenshot.png')
  const documentName = [...entries.keys()].find((name) => /^document\.[A-Za-z0-9]{1,12}$/.test(name))
  const document = documentName ? entries.get(documentName) : null
  if (!metaBytes || !screenshot || !document) throw new Error('The report zip is missing a required file.')
  if (metaBytes.byteLength > MAX_METADATA_BYTES) throw new Error('The report metadata is too large.')
  if (!png(screenshot)) throw new Error('The report screenshot is not a PNG.')
  let metadata
  try {
    metadata = JSON.parse(new TextDecoder().decode(metaBytes))
  } catch {
    throw new Error('The report metadata is invalid.')
  }
  if (metadata?.schema !== 1 || metadata.purpose !== 'rendering-report') throw new Error('The report metadata is invalid.')
  if (!document.byteLength || document.byteLength > MAX_DOCUMENT_BYTES || metadata.documentBytes !== document.byteLength) {
    throw new Error('The report document is invalid.')
  }
  if (metadata.appVersion !== undefined && (typeof metadata.appVersion !== 'string' || !/^[0-9A-Za-z][0-9A-Za-z.+-]{0,39}$/.test(metadata.appVersion))) {
    throw new Error('The report version is invalid.')
  }
  const documentSha256 = await sha256(document)
  if (metadata.documentSha256 && metadata.documentSha256 !== documentSha256) throw new Error('The report document hash is invalid.')
  const extension = documentName.slice(documentName.lastIndexOf('.') + 1).toLowerCase()
  return {
    document,
    screenshot,
    extension,
    hash: documentSha256,
    fileName: cleanFileName(metadata.fileName),
    app: appOf(metadata.kind, extension),
    os: osOf(metadata.platform),
    version: metadata.appVersion || 'unknown',
    note: typeof metadata.note === 'string' ? metadata.note.slice(0, MAX_NOTE_CHARS) : '',
  }
}

function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

/** Fences the reporter's note so nothing in it is read as Markdown, mentions or links. */
function plainNote(note) {
  const text = note || 'No note.'
  const longestRun = Math.max(0, ...(text.match(/`+/g) || []).map((run) => run.length))
  const fence = '`'.repeat(Math.max(3, longestRun + 1))
  return `${fence}\n${text}\n${fence}`
}

/** Puts a file name in a code span, where Linear reads no links, mentions or formatting. */
function codeSpan(text) {
  const longestRun = Math.max(0, ...(text.match(/`+/g) || []).map((run) => run.length))
  const ticks = '`'.repeat(longestRun + 1)
  return `${ticks} ${text} ${ticks}`
}

/** The Markdown for a Linear issue description or a duplicate's comment. */
export function reportMarkdown({ version, os, bytes, note, fileName, screenshotUrl, documentUrl, expires }) {
  const day = new Date(expires).toISOString().slice(0, 10)
  return [
    `**Writan version:** ${version}`,
    `**OS:** ${os}`,
    `**File:** ${codeSpan(fileName)} (${formatBytes(bytes)})`,
    '',
    "**Reporter's note:**",
    plainNote(note),
    '',
    // Links, not an embedded image: Linear copies embedded images into its own storage, where
    // they would outlive the retention promise.
    `[Screenshot](${screenshotUrl}) · [Document](${documentUrl}) · Both are deleted on ${day}.`,
  ].join('\n')
}

function directory(env) {
  return env.REPORT_DIRECTORY.get(env.REPORT_DIRECTORY.idFromName('global'))
}

const fileKeys = (key) => [`reports/${key}/document`, `reports/${key}/screenshot.png`]

async function deleteFiles(env, keys) {
  await env.REPORTS_BUCKET.delete(keys.flatMap(fileKeys))
}

async function ask(stub, path, body) {
  return stub.fetch(new Request(`https://directory${path}`, { method: 'POST', body: JSON.stringify(body ?? {}) }))
}

/**
 * The rate limiter's name for an address: an HMAC of it and today's date, keyed with a worker
 * secret. The Durable Object never stores the address itself, so neither it nor a restored copy
 * of its storage can give it back, and one day's names can't be linked to the next.
 */
async function senderId(env, request) {
  const day = new Date().toISOString().slice(0, 10)
  const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(env.IP_HASH_KEY), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
  const mac = await crypto.subtle.sign('HMAC', key, new TextEncoder().encode(`${day}|${ipOf(request)}`))
  return { id: hex(new Uint8Array(mac)), day }
}

/** Gives back a report's room only once its files are really gone. */
async function abandon(env, stub, key) {
  try {
    await deleteFiles(env, [key])
    await ask(stub, '/forget', { keys: [key] })
  } catch {
    // The files stay booked and retention deletes them.
  }
}

async function postReport(request, env) {
  if (!env.REPORTS_BUCKET || !env.REPORT_DIRECTORY || !env.IP_HASH_KEY) return reply(request, { error: 'Report storage is not configured.' }, 503)
  const stub = directory(env)
  const limited = await ask(stub, '/consume', await senderId(env, request))
  if (limited.status === 429) return reply(request, { error: 'Too many reports from this network.' }, 429)
  const { tooLarge, bytes } = await readCappedBody(request)
  if (tooLarge || bytes.byteLength === 0) return reply(request, { error: 'Report is too large.' }, 413)

  let report
  try {
    report = await parseReport(bytes)
  } catch (err) {
    return reply(request, { error: err instanceof Error ? err.message : String(err) }, 400)
  }

  // 256 random bits name the report's files. The links are only written into the private Linear
  // issue, and stop working when retention deletes the files.
  const key = hex(crypto.getRandomValues(new Uint8Array(32)))
  const size = report.document.byteLength + report.screenshot.byteLength
  const reserved = await ask(stub, '/reserve', { key, bytes: size })
  if (!reserved.ok) return reply(request, { error: 'The report service is full right now. Try again tomorrow.' }, 503)
  const [documentKey, screenshotKey] = fileKeys(key)
  try {
    await env.REPORTS_BUCKET.put(documentKey, report.document, {
      httpMetadata: { contentType: 'application/octet-stream' },
      customMetadata: { fileName: report.fileName },
    })
    await env.REPORTS_BUCKET.put(screenshotKey, report.screenshot, { httpMetadata: { contentType: 'image/png' } })
  } catch {
    await abandon(env, stub, key)
    return reply(request, { error: 'The report could not be stored.' }, 500)
  }

  const origin = new URL(request.url).origin
  const markdown = reportMarkdown({
    version: report.version,
    os: report.os,
    bytes: report.document.byteLength,
    note: report.note,
    fileName: report.fileName,
    screenshotUrl: `${origin}/files/${key}/screenshot.png`,
    documentUrl: `${origin}/files/${key}/document`,
    expires: Date.now() + RETENTION_DAYS * DAY_MS,
  })
  const filed = await ask(stub, '/file', { hash: report.hash, app: report.app, os: report.os, markdown }).catch(() => null)
  if (!filed?.ok) {
    // The files go only when the directory is sure Linear never received their links. Otherwise
    // Linear may hold an issue or comment that links them, and those links must keep working.
    const answer = filed ? await filed.json().catch(() => ({})) : {}
    if (answer.notFiled === true) await abandon(env, stub, key)
    return reply(request, { error: 'The report could not be filed.' }, 502)
  }
  // The same answer whether or not the document was reported before, so sending a copy of a
  // document can't tell anyone whether someone else reported it.
  return reply(request, { ok: true }, 201)
}

function fileResponse(stored, type, downloadName) {
  const headers = {
    'Content-Type': type,
    'Cache-Control': 'private, no-store',
    'X-Content-Type-Options': 'nosniff',
    'X-Robots-Tag': 'noindex',
    'Referrer-Policy': 'no-referrer',
    'Content-Security-Policy': "default-src 'none'; sandbox",
  }
  if (downloadName) {
    const fallback = downloadName.replace(/[^\x20-\x7e]/g, '_')
    let encoded = fallback
    try {
      encoded = encodeURIComponent(downloadName)
    } catch {
      // A lone surrogate cannot be percent-encoded; the ASCII fallback is still a valid name.
    }
    headers['Content-Disposition'] = `attachment; filename="${fallback}"; filename*=UTF-8''${encoded}`
  }
  return new Response(stored.body, { headers })
}

const notFound = () => new Response('Not found.', { status: 404, headers: { 'Content-Type': 'text/plain; charset=utf-8', 'Cache-Control': 'no-store' } })

async function reportFile(env, key, part) {
  if (!env.REPORTS_BUCKET || !env.REPORT_DIRECTORY) return notFound()
  // Only live keys the directory holds reach R2: made-up links cost no R2 operations, and a link
  // stops working at retention even if deleting its files failed.
  const known = await ask(directory(env), '/known', { key })
  if (!known.ok) return notFound()
  const stored = await env.REPORTS_BUCKET.get(`reports/${key}/${part}`)
  if (!stored) return notFound()
  if (part === 'screenshot.png') return fileResponse(stored, 'image/png')
  return fileResponse(stored, 'application/octet-stream', stored.customMetadata?.fileName || 'document')
}

/**
 * Deletes the files of reports that reached retention, then lets the directory forget them. A
 * failed delete leaves them booked, so the next run tries again. The bucket's lifecycle rule
 * (README) deletes anything this misses.
 */
async function expire(env) {
  if (!env.REPORTS_BUCKET || !env.REPORT_DIRECTORY) return
  const stub = directory(env)
  for (;;) {
    const { keys } = await (await ask(stub, '/expired')).json()
    if (!keys.length) return
    await deleteFiles(env, keys)
    const forgot = await ask(stub, '/forget', { keys })
    if (!forgot.ok) throw new Error('The directory did not forget expired files.')
    if (keys.length < EXPIRE_BATCH) return
  }
}

const EXPIRE_BATCH = 400

/** Linear answered, and its answer says the request did nothing. */
// Callers that sent a report's links don't trust this: a GraphQL error can follow a committed
// mutation. It only clears cached Linear ids and marks lookups that changed nothing.
class LinearRefused extends Error {}

/** Thrown by `file` when nothing that carries this report's links can have reached Linear. */
class NotFiled extends Error {}

async function linear(env, query, variables = {}) {
  let res
  try {
    res = await fetch(LINEAR_API, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: env.LINEAR_API_KEY, 'User-Agent': 'writan-report-worker' },
      body: JSON.stringify({ query, variables }),
    })
  } catch {
    throw new Error('Linear could not be reached.')
  }
  const json = await res.json().catch(() => null)
  if (!json) throw new Error(`Linear answered ${res.status}.`)
  const errors = json.errors || []
  const empty = !json.data || Object.values(json.data).every((value) => value == null)
  if (errors.length) {
    // Only the queried entity itself being missing (an error on the top-level field, in an answer
    // that isn't a server error) is "not found"; anything else is just an error.
    if (res.status < 500 && empty && errors.some((e) => /not found/i.test(e.message || '') && (e.path?.length ?? 1) <= 1)) return { notFound: true }
    if (empty && res.status < 500) throw new LinearRefused(`Linear refused the request (${res.status}).`)
    throw new Error(`Linear answered ${res.status} with errors.`)
  }
  if (!res.ok) throw new Error(`Linear answered ${res.status}.`)
  return json.data
}

/**
 * The report counter, the document → Linear issue map for duplicates, the booking of R2 space,
 * and the per-sender rate limit. Filings are serialized so two copies of a new document can't
 * both become issues.
 */
export class ReportDirectory {
  constructor(ctx, env) {
    this.ctx = ctx
    this.env = env
    this.sql = ctx.storage.sql
    this.queue = Promise.resolve()
    this.storedBytes = null
    ctx.blockConcurrencyWhile(async () => {
      this.sql.exec(`
        DROP TABLE IF EXISTS reports;
        DROP TABLE IF EXISTS rate_limits;
        CREATE TABLE IF NOT EXISTS counter (id INTEGER PRIMARY KEY, value INTEGER NOT NULL);
        DROP TABLE IF EXISTS issues;
        CREATE TABLE IF NOT EXISTS linear_issues (
          hash TEXT NOT NULL,
          team_id TEXT NOT NULL,
          issue_id TEXT NOT NULL,
          number INTEGER NOT NULL,
          confirmed INTEGER NOT NULL,
          created_at INTEGER NOT NULL,
          PRIMARY KEY (hash, team_id)
        );
        CREATE INDEX IF NOT EXISTS linear_issues_by_age ON linear_issues (created_at);
        CREATE TABLE IF NOT EXISTS senders (id TEXT NOT NULL, day TEXT NOT NULL, ts INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS senders_by_id ON senders (id);
        CREATE INDEX IF NOT EXISTS senders_by_day ON senders (day);
        CREATE TABLE IF NOT EXISTS files (key TEXT PRIMARY KEY, bytes INTEGER NOT NULL, created_at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS files_by_age ON files (created_at);
        CREATE TABLE IF NOT EXISTS attempts (ts INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS attempts_by_time ON attempts (ts);
        CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      `)
      // Numbering started again at 0001 when the titles dropped the app and OS (2026-12-01).
      // Runs once: the row in migrations marks it done.
      this.sql.exec('CREATE TABLE IF NOT EXISTS migrations (name TEXT PRIMARY KEY)')
      if (!this.sql.exec("SELECT 1 FROM migrations WHERE name = 'counter-restart-1'").toArray().length) {
        this.sql.exec('DELETE FROM counter')
        this.sql.exec("INSERT INTO migrations (name) VALUES ('counter-restart-1')")
      }
    })
  }

  /** Counts one post from a sender; the id is already an HMAC of the address and the day. */
  consume(id, day, now = Date.now()) {
    if (!/^[0-9a-f]{64}$/.test(id)) return false
    const rows = this.sql.exec('SELECT COUNT(*) AS c FROM senders WHERE id = ?', id).toArray()
    if (Number(rows[0]?.c || 0) >= MAX_POSTS_PER_IP) return false
    this.sql.exec('INSERT INTO senders (id, day, ts) VALUES (?, ?, ?)', id, String(day), now)
    return true
  }

  /** Hourly: forgets yesterday's senders, old write attempts and duplicate mappings past retention. */
  sweep(now = Date.now()) {
    const today = new Date(now).toISOString().slice(0, 10)
    this.sql.exec('DELETE FROM senders WHERE day < ?', today)
    this.sql.exec('DELETE FROM attempts WHERE ts < ?', now - DAY_MS)
    this.sql.exec('DELETE FROM linear_issues WHERE created_at < ?', now - EXPIRE_AFTER_MS)
  }

  /** Lazily caches total stored bytes in memory so `reserve()` avoids a full-table SUM scan. */
  storedTotal() {
    if (this.storedBytes === null) {
      this.storedBytes = Number(this.sql.exec('SELECT COALESCE(SUM(bytes), 0) AS b FROM files').toArray()[0]?.b || 0)
    }
    return this.storedBytes
  }

  /**
   * Books room for one report's files. Every booking counts against the day's 100 for good, even
   * if the upload fails, so failures can't buy extra R2 writes. Stored bytes are only given back
   * once the files are deleted.
   */
  reserve(key, bytes, now = Date.now()) {
    if (!/^[0-9a-f]{64}$/.test(key) || !Number.isFinite(bytes) || !(bytes > 0)) return false
    const today = Number(this.sql.exec('SELECT COUNT(*) AS c FROM attempts WHERE ts >= ?', now - DAY_MS).toArray()[0]?.c || 0)
    if (today >= MAX_REPORTS_PER_DAY) return false
    const stored = this.storedTotal()
    if (stored + bytes > MAX_STORED_BYTES) return false
    this.sql.exec('INSERT INTO attempts (ts) VALUES (?)', now)
    this.sql.exec('INSERT INTO files (key, bytes, created_at) VALUES (?, ?, ?)', key, bytes, now)
    this.storedBytes = stored + bytes
    return true
  }

  /** Called only after the files are deleted from R2. */
  forget(keys) {
    for (const rawKey of keys) {
      const key = String(rawKey)
      if (this.storedBytes !== null) {
        const rows = this.sql.exec('SELECT bytes FROM files WHERE key = ?', key).toArray()
        if (rows.length > 0) {
          this.sql.exec('DELETE FROM files WHERE key = ?', key)
          this.storedBytes = Math.max(0, this.storedBytes - Number(rows[0].bytes || 0))
        }
      } else {
        this.sql.exec('DELETE FROM files WHERE key = ?', key)
      }
    }
  }

  expired(now = Date.now()) {
    return this.sql
      .exec('SELECT key FROM files WHERE created_at < ? ORDER BY created_at LIMIT ?', now - EXPIRE_AFTER_MS, EXPIRE_BATCH)
      .toArray()
      .map((row) => row.key)
  }

  known(key, now = Date.now()) {
    return this.sql.exec('SELECT 1 FROM files WHERE key = ? AND created_at >= ?', key, now - EXPIRE_AFTER_MS).toArray().length > 0
  }

  nextNumber() {
    const rows = this.sql.exec('SELECT value FROM counter WHERE id = 1').toArray()
    const value = Number(rows[0]?.value || 0) + 1
    this.sql.exec('INSERT OR REPLACE INTO counter (id, value) VALUES (1, ?)', value)
    return value
  }

  setting(key) {
    return this.sql.exec('SELECT value FROM settings WHERE key = ?', key).toArray()[0]?.value
  }

  /** Finds the team named by LINEAR_TEAM_KEY and the "Rendering report" label, creating the label once. */
  async linearTarget() {
    const teamKey = this.env.LINEAR_TEAM_KEY || 'WRI'
    const cached = this.setting(`linear:${teamKey}`)
    if (cached) return JSON.parse(cached)
    const { teams } = await linear(this.env, 'query($key: String!) { teams(filter: { key: { eq: $key } }) { nodes { id } } }', { key: teamKey })
    const teamId = teams?.nodes?.[0]?.id
    if (!teamId) throw new LinearRefused(`Linear has no team ${teamKey}.`)
    const { issueLabels } = await linear(
      this.env,
      'query($name: String!) { issueLabels(filter: { name: { eq: $name } }) { nodes { id team { id } } } }',
      { name: LINEAR_LABEL },
    )
    let labelId = issueLabels?.nodes?.find((l) => !l.team || l.team.id === teamId)?.id
    if (!labelId) {
      const created = await linear(
        this.env,
        'mutation($input: IssueLabelCreateInput!) { issueLabelCreate(input: $input) { issueLabel { id } } }',
        { input: { name: LINEAR_LABEL, color: '#e5484d', teamId } },
      )
      labelId = created.issueLabelCreate?.issueLabel?.id
      if (!labelId) throw new LinearRefused('Linear did not create the label.')
    }
    const target = { teamId, labelId }
    this.sql.exec('INSERT OR REPLACE INTO settings (key, value) VALUES (?, ?)', `linear:${teamKey}`, JSON.stringify(target))
    return target
  }

  /** 'missing', 'closed' (deleted, archived, done or canceled) or 'open', for adding to. */
  async issueState(issueId) {
    const data = await linear(this.env, 'query($id: String!) { issue(id: $id) { trashed archivedAt state { type } } }', { id: issueId })
    if (data.notFound || !data.issue) return 'missing'
    if (data.issue.trashed || data.issue.archivedAt) return 'closed'
    return ['completed', 'canceled', 'duplicate'].includes(data.issue.state?.type) ? 'closed' : 'open'
  }

  async file(input) {
    let sent = false
    try {
      return await this.fileOnce(input, () => (sent = true))
    } catch (err) {
      // Once a request carrying the report's links went out, Linear may hold them whatever it
      // answered, so the files stay until retention. Before that, nothing links them.
      if (!sent) throw new NotFiled(err instanceof Error ? err.message : String(err))
      if (err instanceof LinearRefused) this.sql.exec('DELETE FROM settings WHERE key LIKE ?', 'linear:%')
      throw err
    }
  }

  /** Files one report. `sending()` is called just before a request that carries its links. */
  async fileOnce(input, sending) {
    if (!this.env.LINEAR_API_KEY) throw new Error('Linear is not configured.')
    if (!/^[0-9a-f]{64}$/.test(input.hash) || typeof input.markdown !== 'string') throw new Error('Invalid report filing.')
    const { teamId, labelId } = await this.linearTarget()
    const now = Date.now()
    const existing = this.sql
      .exec('SELECT issue_id, number, confirmed FROM linear_issues WHERE hash = ? AND team_id = ? AND created_at >= ?', input.hash, teamId, now - EXPIRE_AFTER_MS)
      .toArray()[0]
    const state = existing ? await this.issueState(existing.issue_id) : 'missing'
    if (existing && state === 'open') {
      this.sql.exec('UPDATE linear_issues SET confirmed = 1 WHERE hash = ? AND team_id = ?', input.hash, teamId)
      sending()
      const data = await linear(
        this.env,
        'mutation($input: CommentCreateInput!) { commentCreate(input: $input) { success } }',
        { input: { issueId: existing.issue_id, body: `**Reported again.**\n\n${input.markdown}` } },
      )
      if (data.notFound || !data.commentCreate?.success) throw new Error('Linear did not confirm the comment.')
      return { duplicate: true, number: Number(existing.number) }
    }
    // The issue's id is chosen here and recorded before asking Linear. While Linear shows no issue
    // with it, a retry asks again with the same id, so a lost answer can't lead to two issues. An
    // id Linear shows as closed was used, so the document gets a new issue with a new id.
    const pending = existing && !existing.confirmed && state === 'missing'
    const issueId = pending ? existing.issue_id : crypto.randomUUID()
    const number = pending ? Number(existing.number) : this.nextNumber()
    this.sql.exec(
      'INSERT OR REPLACE INTO linear_issues (hash, team_id, issue_id, number, confirmed, created_at) VALUES (?, ?, ?, ?, 0, ?)',
      input.hash,
      teamId,
      issueId,
      number,
      now,
    )
    // The app and OS are in the description, so the title is only the number.
    const title = `Rendering report ${String(number).padStart(4, '0')}`
    sending()
    const data = await linear(
      this.env,
      'mutation($input: IssueCreateInput!) { issueCreate(input: $input) { issue { id } } }',
      { input: { id: issueId, teamId, labelIds: [labelId], title, description: input.markdown } },
    )
    if (data.issueCreate?.issue?.id !== issueId) throw new Error('Linear did not confirm the issue.')
    this.sql.exec('UPDATE linear_issues SET confirmed = 1, created_at = ? WHERE hash = ? AND team_id = ? AND issue_id = ?', Date.now(), input.hash, teamId, issueId)
    return { duplicate: false, number }
  }

  fileQueued(input) {
    const run = this.queue.then(() => this.file(input))
    this.queue = run.catch(() => {})
    return run
  }

  async fetch(request) {
    const url = new URL(request.url)
    if (request.method !== 'POST') return Response.json({ error: 'Not found.' }, { status: 404 })
    const body = await request.json().catch(() => ({}))
    switch (url.pathname) {
      case '/consume':
        return new Response(null, { status: this.consume(String(body.id), String(body.day)) ? 204 : 429 })
      case '/sweep':
        this.sweep()
        return new Response(null, { status: 204 })
      case '/reserve':
        return new Response(null, { status: this.reserve(String(body.key), Number(body.bytes)) ? 204 : 507 })
      case '/forget':
        this.forget(Array.isArray(body.keys) ? body.keys : [])
        return new Response(null, { status: 204 })
      case '/expired':
        return Response.json({ keys: this.expired() })
      case '/known':
        return new Response(null, { status: this.known(String(body.key)) ? 204 : 404 })
      case '/file':
        try {
          return Response.json(await this.fileQueued(body))
        } catch (err) {
          const message = err instanceof Error ? err.message : String(err)
          return Response.json({ error: message, notFiled: err instanceof NotFiled }, { status: 502 })
        }
    }
    return Response.json({ error: 'Not found.' }, { status: 404 })
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url)
    const file = /^\/files\/([0-9a-f]{64})\/(screenshot\.png|document)$/.exec(url.pathname)
    if (file) return request.method === 'GET' ? reportFile(env, file[1], file[2]) : notFound()
    if (request.method === 'OPTIONS') return new Response(null, { status: 204, headers: cors(request) })
    if (url.pathname === '/health') return reply(request, { ok: true })
    if (url.pathname === '/reports' && request.method === 'POST') return postReport(request, env)
    return reply(request, { error: 'Not found.' }, 404)
  },
  async scheduled(_event, env, ctx) {
    const run = (async () => {
      try {
        await expire(env)
      } finally {
        if (env.REPORT_DIRECTORY) await ask(directory(env), '/sweep')
      }
    })()
    ctx.waitUntil(run)
    await run
  },
}
