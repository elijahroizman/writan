// Writan 6-digit code directory for internet sharing.
//
// Maps six-digit join codes to a host's iroh address and session id, in one SQLite-backed Durable
// Object, so codes are unique and rate limited per address. A code lasts ten minutes unless the
// host renews it, which Writan does every couple of minutes while it shares, so a code ends soon
// after the host stops. Documents and edits never pass through here; it only introduces the apps
// to each other.
//
// Each request is one RPC call to the object. Every RPC method runs without awaiting, so the
// object's one-request-at-a-time guarantee makes each check and change atomic, and the ones that
// write several rows do it in a transaction. Old rows are deleted by the object's alarm, which is
// set for when the next row may go. Wrong codes are counted in memory and write nothing.
//
// PRIVACY.md says how long the addresses of computers that create codes are kept. Whenever there's
// a create event, the alarm is set for when it has to go.

import { DurableObject } from "cloudflare:workers";

const ROOM_TTL_MS = 10 * 60 * 1000;
const RETENTION_MS = 24 * 60 * 60 * 1000;
const MISS_WINDOW_MS = 60 * 1000;
const MAX_MISSES_PER_IP = 5;
const CREATE_WINDOW_MS = 10 * 60 * 1000;
const MAX_CREATES_PER_IP = 30;
const MAX_ADDR_BYTES = 8192;
const MAX_BODY_BYTES = 2 * MAX_ADDR_BYTES;
// The alarm time is rounded up to this, so rows that may go within the same hour go in one alarm.
const PRUNE_ROUND_MS = 60 * 60 * 1000;
// The same for create events, which hold IP addresses, so they go within 12 minutes. However many
// codes are made, that's at most one alarm every two minutes.
const EVENT_ROUND_MS = 2 * 60 * 1000;
// An alarm this late is taken to be gone, and the next request asks storage about it.
const ALARM_LATE_MS = 10 * 60 * 1000;
// At most this many addresses' wrong codes are tracked at once (a few MB).
const MAX_TRACKED_ADDRESSES = 20_000;

const CODE_RE = /^\d{6}$/;

// `keepUntil` is the last moment a row must stay. It may go from the next millisecond, so its alarm
// is the first whole `round` after that.
const alarmAfter = (keepUntil, round) => Math.ceil((keepUntil + 1) / round) * round;
const roomAlarm = (expiresAt) => alarmAfter(expiresAt + RETENTION_MS, PRUNE_ROUND_MS);
const eventAlarm = (ts) => alarmAfter(ts + CREATE_WINDOW_MS, EVENT_ROUND_MS);

const UTF8_ENCODER = new TextEncoder();
const UTF8_DECODER = new TextDecoder();

function json(body, status = 200, extraHeaders = {}) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
      ...extraHeaders,
    },
  });
}

// 100000 to 999999: codes starting with 0 are for the local network, which the app never asks
// about here.
function randomCode() {
  // Rejection-sample to avoid modulo bias on 900_000.
  const limit = 4_294_800_000;
  const buf = new Uint32Array(1);
  for (;;) {
    crypto.getRandomValues(buf);
    if (buf[0] < limit) {
      return String(100_000 + (buf[0] % 900_000));
    }
  }
}

function randomSecret() {
  const bytes = new Uint8Array(24);
  crypto.getRandomValues(bytes);
  let binary = "";
  for (let i = 0; i < bytes.length; i++) binary += String.fromCharCode(bytes[i]);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function constantTimeEqual(a, b) {
  const ab = UTF8_ENCODER.encode(a);
  const bb = UTF8_ENCODER.encode(b);
  if (ab.length !== bb.length) return false;
  let diff = 0;
  for (let i = 0; i < ab.length; i++) diff |= ab[i] ^ bb[i];
  return diff === 0;
}

function bearerToken(request) {
  const auth = request.headers.get("authorization") || "";
  const match = auth.match(/^Bearer\s+([A-Za-z0-9_-]{16,128})$/);
  return match ? match[1] : null;
}

// Who's asking, for rate limits: the address Cloudflare saw. Over IPv6 one
// person usually has a whole /64, so that counts as one.
function clientKey(request) {
  const ip = request.headers.get("cf-connecting-ip") || "unknown";
  if (!ip.includes(":")) return ip;
  const [head, tail] = ip.toLowerCase().split("::");
  const h = head ? head.split(":") : [];
  const t = tail ? tail.split(":") : [];
  const groups = tail === undefined ? h : [...h, ...Array(Math.max(0, 8 - h.length - t.length)).fill("0"), ...t];
  return groups.slice(0, 4).map((g) => g.replace(/^0+(?=.)/, "")).join(":") + "::/64";
}

// The body as text, reading at most `max` bytes: null when it's longer.
async function readCapped(request, max) {
  if (!request.body) return "";
  const reader = request.body.getReader();
  const chunks = [];
  let size = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    size += value.byteLength;
    // Past the limit, the rest is read and dropped: Cloudflare caps a body anyway, and a response
    // before the body is read restarts the Worker.
    if (size > max) {
      chunks.length = 0;
      continue;
    }
    chunks.push(value);
  }
  if (size > max) return null;
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const c of chunks) {
    bytes.set(c, at);
    at += c.byteLength;
  }
  return UTF8_DECODER.decode(bytes);
}

// Parses `endpointAddr` from JSON text: `{ addr }`, or `{ error }` as a Response.
// With `optional`, an empty body gives `{ addr: null }`.
function parseAddr(text, optional = false) {
  if (optional && !text.trim()) return { addr: null };
  let payload;
  try {
    payload = JSON.parse(text);
  } catch {
    return { error: json({ error: "Invalid JSON body." }, 400) };
  }
  if (!payload || typeof payload.endpointAddr !== "object" || payload.endpointAddr === null) {
    return { error: json({ error: "Missing endpointAddr object." }, 400) };
  }
  const addr = JSON.stringify(payload.endpointAddr);
  if (addr.length > MAX_ADDR_BYTES) return { error: json({ error: "endpointAddr is too large." }, 413) };
  return { addr };
}

// Reads the body once, here, and no more than an address needs, so the object never holds a big
// body and gets the address as an RPC argument.
async function readValidatedAddr(request, optional = false) {
  const cl = Number(request.headers.get("content-length") || 0);
  if (cl > MAX_BODY_BYTES) return { error: json({ error: "Request too large." }, 413) };
  const text = await readCapped(request, MAX_BODY_BYTES);
  if (text === null) return { error: json({ error: "Request too large." }, 413) };
  return parseAddr(text, optional);
}

export class RoomDirectory extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.ctx = ctx;
    this.sql = ctx.storage.sql;
    // The alarm's time as stored, kept here so a write doesn't have to ask storage.
    this.alarmAt = null;
    // Set when an alarm failed or storing one failed: what storage holds is unknown until the next
    // request asks it (`checkAlarm`). Meanwhile writes don't set an alarm, so they can't replace a
    // retry Cloudflare has pending.
    this.alarmFailed = false;
    this.alarmCheck = null;
    // Each address's wrong codes in the last minute, oldest first, and the addresses in the order
    // of their last wrong code. Kept in memory, not SQLite, so a wrong code writes no row. A timer
    // stays set until the newest one is a minute old, which keeps the object from hibernating and
    // losing them sooner.
    this.misses = new Map();
    this.missTimer = null;
    ctx.blockConcurrencyWhile(async () => {
      this.sql.exec(`
        CREATE TABLE IF NOT EXISTS rooms (
          code TEXT PRIMARY KEY,
          endpoint_addr TEXT NOT NULL,
          host_secret TEXT NOT NULL,
          expires_at INTEGER NOT NULL,
          created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS rate_limits (
          ip TEXT NOT NULL,
          kind TEXT NOT NULL,
          ts INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_rate_limits_ip_kind_ts
          ON rate_limits (ip, kind, ts);
        DROP INDEX IF EXISTS idx_rooms_expires_at;
        DROP INDEX IF EXISTS idx_rate_limits_ts;
      `);
      this.alarmAt = await ctx.storage.getAlarm();
      // Rows from before alarms existed, or after a lost alarm, still get an alarm.
      if (this.alarmAt === null) this.scheduleNextPrune();
      // The version before this one left events waiting for the rooms' alarm.
      else this.scheduleEvents();
    });
  }

  // Keeps expired rooms a day so a host that slept can still renew or rotate with its hostSecret;
  // lookups only see rooms that haven't run out. Older versions also kept wrong codes here, as
  // `miss` events; they go the same way. Only the alarm prunes, so `expires_at` and `ts` have no
  // index: one would add a row write to every renewal to save reads in the alarm. Reads the rooms
  // once when none may go yet, as in most alarms for create events. Returns when the oldest room
  // left runs out, or null.
  prune(now) {
    this.sql.exec("DELETE FROM rate_limits WHERE ts < ?", now - CREATE_WINDOW_MS);
    const oldest = this.oldest("rooms", "expires_at");
    if (oldest === null || oldest >= now - RETENTION_MS) return oldest;
    this.sql.exec("DELETE FROM rooms WHERE expires_at < ?", now - RETENTION_MS);
    return this.oldest("rooms", "expires_at");
  }

  oldest(table, column) {
    const t = this.sql.exec(`SELECT MIN(${column}) AS t FROM ${table}`).toArray()[0]?.t;
    return t === null || t === undefined ? null : Number(t);
  }

  // Sets the alarm, unless there's one by then. Only ever moves it earlier.
  setAlarmAt(when) {
    if (this.alarmAt !== null && this.alarmAt <= when) return;
    this.alarmAt = when;
    // Requests don't await it: the output gate holds the response until the alarm is stored, and
    // a storage failure resets the object, whose constructor reads the stored alarm again. If the
    // call itself is refused, the next request asks storage. `alarm()` awaits it, so a refusal
    // there fails the alarm and Cloudflare retries it.
    let write;
    try {
      write = Promise.resolve(this.ctx.storage.setAlarm(when));
    } catch (e) {
      write = Promise.reject(e);
    }
    write.catch(() => {
      if (this.alarmAt !== when) return;
      this.alarmAt = null;
      this.alarmFailed = true;
    });
    return write;
  }

  // After a write that needs an alarm by `when`. The next creates and renewals find that one set
  // and write none: each alarm sets the next one from what's left.
  noteWrite(when) {
    if (!this.alarmFailed) this.setAlarmAt(when);
  }

  // Sets the alarm for when the next row may go, given when the oldest room runs out. Reads the
  // tables, since `expires_at` and `ts` have no index, so it only runs in the alarm and on a cold
  // start without an alarm. Returns the alarm write, if any.
  scheduleNextPrune(room = this.oldest("rooms", "expires_at")) {
    const event = this.oldest("rate_limits", "ts");
    const times = [];
    if (room !== null) times.push(roomAlarm(room));
    if (event !== null) times.push(eventAlarm(event));
    if (times.length) return this.setAlarmAt(Math.min(...times));
  }

  // Moves the alarm earlier if there are create events it would keep too long. They're few: only
  // those of the last minutes. Never sets one for the past: a retry Cloudflare has pending is
  // stored with the time its alarm was due, and stays.
  scheduleEvents() {
    const event = this.oldest("rate_limits", "ts");
    if (event !== null) this.setAlarmAt(Math.max(eventAlarm(event), Date.now()));
  }

  // Cloudflare retries a failed alarm up to six times, then drops it.
  async alarm() {
    this.alarmAt = null;
    try {
      await this.scheduleNextPrune(this.prune(Date.now()));
      this.alarmFailed = false;
    } catch (e) {
      this.alarmFailed = true;
      throw e;
    }
  }

  // With no alarm but rows left, sets one: for the create events, or else for the next hour. It
  // only checks whether a room exists: finding the oldest reads them all, so the alarm does that.
  repairAlarm(now) {
    if (this.alarmAt !== null || this.alarmFailed) return;
    this.scheduleEvents();
    if (this.hasRow("rooms")) this.setAlarmAt(alarmAfter(now, PRUNE_ROUND_MS));
  }

  // Before each request, after a failure: asks storage for the alarm. A retry Cloudflare has
  // pending is kept, and asked about again on the next request, since a failed last retry leaves
  // it stored a moment before Cloudflare drops it. With none stored, puts one back if any row is
  // left. The failure is forgotten only then, or when an alarm succeeds. Runs beside the request,
  // once at a time; on SQLite storage `getAlarm` reads local state and costs nothing.
  checkAlarm() {
    // An alarm long past its time should have run and cleared this: Cloudflare dropped it, maybe
    // while the object restarted, so ask storage too.
    if (this.alarmAt !== null && this.alarmAt < Date.now() - ALARM_LATE_MS) this.alarmFailed = true;
    if (!this.alarmFailed || this.alarmCheck) return;
    this.alarmCheck = this.ctx.storage
      .getAlarm()
      .then((stored) => {
        if (stored !== null) {
          this.alarmAt = stored;
          // One still to come isn't a retry, so nothing is wrong with it.
          if (stored > Date.now()) this.alarmFailed = false;
          // The write that failed may have been the one for the create events.
          this.scheduleEvents();
          return;
        }
        this.alarmAt = null;
        this.alarmFailed = false;
        this.repairAlarm(Date.now());
      })
      .catch(() => {})
      .finally(() => {
        this.alarmCheck = null;
      });
  }

  countRecentCreates(ip, now) {
    const rows = this.sql
      .exec(
        "SELECT COUNT(*) AS c FROM rate_limits WHERE ip = ? AND kind = 'create' AND ts >= ?",
        ip,
        now - CREATE_WINDOW_MS,
      )
      .toArray();
    return Number(rows[0]?.c ?? 0);
  }

  // How many wrong codes `ip` tried in the last minute.
  recentMisses(ip, now) {
    const list = this.misses.get(ip);
    if (!list) return 0;
    while (list.length && list[0] < now - MISS_WINDOW_MS) list.shift();
    if (!list.length) this.misses.delete(ip);
    return list.length;
  }

  // How long until the tracker has room for one more address: 0 when it has. Addresses whose
  // minute has passed leave from the front.
  missRoomIn(now) {
    for (const [ip, list] of this.misses) {
      if (this.misses.size < MAX_TRACKED_ADDRESSES) return 0;
      const last = list[list.length - 1];
      if (last >= now - MISS_WINDOW_MS) return last + MISS_WINDOW_MS + 1 - now;
      this.misses.delete(ip);
    }
    return 0;
  }

  recordMiss(ip, now) {
    const list = this.misses.get(ip) || [];
    list.push(now);
    // Moves the address to the back, so the front is always the one whose last miss is oldest.
    this.misses.delete(ip);
    this.misses.set(ip, list);
    clearTimeout(this.missTimer);
    this.missTimer = setTimeout(() => {
      this.missTimer = null;
      this.misses.clear();
    }, MISS_WINDOW_MS + 1000);
    // Node only: don't hold a test run open.
    this.missTimer?.unref?.();
  }

  allocateCode(now, except = null) {
    for (let attempt = 0; attempt < 32; attempt++) {
      const code = randomCode();
      if (code === except) continue;
      const existing = this.sql
        .exec("SELECT expires_at FROM rooms WHERE code = ?", code)
        .toArray();
      if (existing.length === 0 || Number(existing[0].expires_at) <= now) {
        if (existing.length > 0) {
          this.sql.exec("DELETE FROM rooms WHERE code = ?", code);
        }
        return code;
      }
    }
    return null;
  }

  insertRoom(code, addr, secret, now) {
    const expiresAt = now + ROOM_TTL_MS;
    this.sql.exec(
      "INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)",
      code,
      addr,
      secret,
      expiresAt,
      now,
    );
    return expiresAt;
  }

  // The host's row for a room the directory still keeps, or null when the secret is wrong or the
  // room is gone.
  hostRow(code, secret, now) {
    const rows = this.sql
      .exec(
        "SELECT endpoint_addr, host_secret FROM rooms WHERE code = ? AND expires_at >= ?",
        code,
        now - RETENTION_MS,
      )
      .toArray();
    if (rows.length === 0 || !constantTimeEqual(String(rows[0].host_secret), secret)) return null;
    return rows[0];
  }

  create(ip, addr) {
    const now = Date.now();
    this.checkAlarm();
    if (this.countRecentCreates(ip, now) >= MAX_CREATES_PER_IP) return { status: 429 };
    // All or nothing: a failed write can't leave a room without its create event.
    const res = this.ctx.storage.transactionSync(() => {
      const code = this.allocateCode(now);
      if (!code) return { status: 503 };
      const hostSecret = randomSecret();
      const expiresAt = this.insertRoom(code, addr, hostSecret, now);
      this.sql.exec("INSERT INTO rate_limits (ip, kind, ts) VALUES (?, 'create', ?)", ip, now);
      return { status: 201, code, expiresAt, ttlSecs: ROOM_TTL_MS / 1000, hostSecret };
    });
    if (res.status === 201) this.noteWrite(eventAlarm(now));
    return res;
  }

  lookup(ip, code) {
    const now = Date.now();
    this.checkAlarm();
    const misses = this.recentMisses(ip, now);
    if (misses >= MAX_MISSES_PER_IP) return { status: 429, retryAfter: 60 };
    // Too many addresses guessing at once to track: only those already tracked may look up, until
    // the oldest one's minute has passed.
    if (misses === 0) {
      const wait = this.missRoomIn(now);
      if (wait > 0) return { status: 429, retryAfter: Math.ceil(wait / 1000) };
    }
    const rows = this.sql
      .exec(
        "SELECT endpoint_addr, expires_at FROM rooms WHERE code = ? AND expires_at > ?",
        code,
        now,
      )
      .toArray();
    if (rows.length === 0) {
      this.recordMiss(ip, now);
      return { status: 404 };
    }
    return {
      status: 200,
      endpointAddr: JSON.parse(String(rows[0].endpoint_addr)),
      expiresAt: Number(rows[0].expires_at),
    };
  }

  rotate(oldCode, secret, addr) {
    const now = Date.now();
    this.checkAlarm();
    // All or nothing: a failed insert can't leave the old code deleted.
    const res = this.ctx.storage.transactionSync(() => {
      const row = this.hostRow(oldCode, secret, now);
      if (!row) return { status: 404 };
      const code = this.allocateCode(now, oldCode);
      if (!code) return { status: 503 };
      this.sql.exec("DELETE FROM rooms WHERE code = ?", oldCode);
      const expiresAt = this.insertRoom(code, addr ?? String(row.endpoint_addr), secret, now);
      return { status: 200, code, expiresAt, ttlSecs: ROOM_TTL_MS / 1000 };
    });
    if (res.status === 200) this.noteWrite(roomAlarm(res.expiresAt));
    return res;
  }

  // Another ten minutes for the same code. A code that ran out comes back while the directory
  // still has it, since nobody else can have it then: a host that slept keeps its code.
  renew(code, secret) {
    const now = Date.now();
    this.checkAlarm();
    if (!this.hostRow(code, secret, now)) return { status: 404 };
    const expiresAt = now + ROOM_TTL_MS;
    this.sql.exec("UPDATE rooms SET expires_at = ? WHERE code = ?", expiresAt, code);
    this.noteWrite(roomAlarm(expiresAt));
    return { status: 200, expiresAt, ttlSecs: ROOM_TTL_MS / 1000 };
  }

  remove(code, secret) {
    const now = Date.now();
    this.checkAlarm();
    if (!this.hostRow(code, secret, now)) return { status: 404 };
    this.sql.exec("DELETE FROM rooms WHERE code = ?", code);
    if (this.alarmAt === null) {
      this.repairAlarm(now);
    } else if (!this.hasRow("rooms") && !this.hasRow("rate_limits")) {
      // With nothing left there's nothing to wake for. Create events have their alarm already.
      this.alarmAt = null;
      this.ctx.storage.deleteAlarm();
    }
    return { status: 204 };
  }

  hasRow(table) {
    return this.sql.exec(`SELECT 1 FROM ${table} LIMIT 1`).toArray().length > 0;
  }
}

// Writan's web build for guests (writan.pages.dev, and a subdomain for each release's build), and a
// local test build, may look codes up from the page. Only lookups: the host's calls come from the
// app, which isn't a web page.
const WEB_ORIGIN = /^(https:\/\/([a-z0-9-]+\.)?writan\.pages\.dev|http:\/\/(localhost|127\.0\.0\.1)(:\d+)?)$/;

function withCors(request, response) {
  const origin = request.headers.get("origin");
  if (!origin || !WEB_ORIGIN.test(origin)) return response;
  const headers = new Headers(response.headers);
  headers.set("access-control-allow-origin", origin);
  headers.set("vary", "origin");
  return new Response(response.body, { status: response.status, headers });
}

const NOT_FOUND_OR_UNAUTHORIZED = "Room not found or unauthorized.";
const NO_CODE = "Could not allocate a join code. Try again.";

// The one object every request goes to. Its name is the one the first version used, so its rooms
// carry over.
function directory(env) {
  return env.ROOMS.get(env.ROOMS.idFromName("global"));
}

async function handle(request, env) {
  const url = new URL(request.url);
  if (request.method === "GET" && url.pathname === "/health") {
    return json({ ok: true });
  }

  const ip = clientKey(request);

  if (request.method === "POST" && url.pathname === "/rooms") {
    const body = await readValidatedAddr(request);
    if (body.error) return body.error;
    const res = await directory(env).create(ip, body.addr);
    if (res.status === 429) {
      return json({ error: "Too many share rooms created. Try again shortly." }, 429, {
        "retry-after": "60",
      });
    }
    if (res.status !== 201) return json({ error: NO_CODE }, res.status);
    return json(
      { code: res.code, expiresAt: res.expiresAt, ttlSecs: res.ttlSecs, hostSecret: res.hostSecret },
      201,
    );
  }

  const rotateMatch = url.pathname.match(/^\/rooms\/(\d{6})\/rotate$/);
  if (request.method === "POST" && rotateMatch) {
    const secret = bearerToken(request);
    const body = await readValidatedAddr(request, true);
    if (!secret) return json({ error: "Missing host authorization." }, 401);
    if (body.error) return body.error;
    const res = await directory(env).rotate(rotateMatch[1], secret, body.addr);
    if (res.status === 404) return json({ error: NOT_FOUND_OR_UNAUTHORIZED }, 404);
    if (res.status !== 200) return json({ error: NO_CODE }, res.status);
    return json({ code: res.code, expiresAt: res.expiresAt, ttlSecs: res.ttlSecs });
  }

  const renewMatch = url.pathname.match(/^\/rooms\/(\d{6})\/renew$/);
  if (request.method === "POST" && renewMatch) {
    const secret = bearerToken(request);
    if (!secret) return json({ error: "Missing host authorization." }, 401);
    const res = await directory(env).renew(renewMatch[1], secret);
    if (res.status !== 200) return json({ error: NOT_FOUND_OR_UNAUTHORIZED }, 404);
    return json({ expiresAt: res.expiresAt, ttlSecs: res.ttlSecs });
  }

  const roomMatch = url.pathname.match(/^\/rooms\/([^/]+)$/);
  if (roomMatch) {
    const code = roomMatch[1];
    if (request.method === "GET") {
      if (!CODE_RE.test(code)) return json({ error: "Code must be six digits." }, 400);
      const res = await directory(env).lookup(ip, code);
      if (res.status === 429) {
        return json({ error: "Too many wrong codes. Wait a minute and try again." }, 429, {
          "retry-after": String(res.retryAfter ?? 60),
        });
      }
      if (res.status !== 200) return json({ error: "No active share for that code." }, 404);
      return json({ endpointAddr: res.endpointAddr, expiresAt: res.expiresAt });
    }
    if (request.method === "DELETE") {
      if (!CODE_RE.test(code)) return json({ error: "Code must be six digits." }, 400);
      const secret = bearerToken(request);
      if (!secret) return json({ error: "Missing host authorization." }, 401);
      const res = await directory(env).remove(code, secret);
      if (res.status !== 204) return json({ error: NOT_FOUND_OR_UNAUTHORIZED }, 404);
      return new Response(null, { status: 204 });
    }
  }

  return json({ error: "Not found." }, 404);
}

export default {
  async fetch(request, env) {
    let response;
    try {
      response = await handle(request, env);
    } catch {
      response = json({ error: "The code directory is unavailable. Try again shortly." }, 503);
    }
    return request.method === "GET" ? withCors(request, response) : response;
  },
};
