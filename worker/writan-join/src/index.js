// Writan 6-digit code directory for internet sharing.
//
// Maps six-digit join codes (100000..999999) to a host's iroh address and session id across
// prefix-sharded SQLite Durable Objects (`room:10`..`room:99`), with per-IP rate limiting
// sharded across fixed IP-hash buckets (`rl:00`..`rl:63`) so global per-IP limits still apply
// across all 90 room shards. A code lasts ten minutes unless the host renews it, which Writan
// does every couple of minutes while it shares, so a code ends soon after the host stops.
// Expired rows are filtered at read time and pruned asynchronously by Durable Object alarms.
// Documents and edits never pass through here; it only introduces the apps to each other.

import { DurableObject } from "cloudflare:workers";

const ROOM_TTL_MS = 10 * 60 * 1000;
const RETENTION_MS = 24 * 60 * 60 * 1000;
const ALARM_INTERVAL_MS = 10 * 60 * 1000;
const MISS_WINDOW_MS = 60 * 1000;
const MAX_MISSES_PER_IP = 5;
const CREATE_WINDOW_MS = 10 * 60 * 1000;
const MAX_CREATES_PER_IP = 30;
const MAX_ADDR_BYTES = 8192;
const MAX_BODY_BYTES = 2 * MAX_ADDR_BYTES;

const ROOM_SHARD_COUNT = 90;
const RATE_LIMIT_SHARD_COUNT = 64;
const LEGACY_SHARD = "global";

const CODE_RE = /^\d{6}$/;
const PREFIX_RE = /^[1-9]\d$/;

const UTF8_ENCODER = new TextEncoder();
const UTF8_DECODER = new TextDecoder();

// Tracks namespaces whose legacy `"global"` DO has already drained to 0 rooms so normal traffic
// stops touching `"global"` completely after cutover.
const drainedLegacyNamespaces = new WeakSet();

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

// Uniformly sample an integer in [0, bound) without modulo bias.
function randomUint(bound) {
  const limit = Math.floor(0x1_0000_0000 / bound) * bound;
  const buf = new Uint32Array(1);
  for (;;) {
    crypto.getRandomValues(buf);
    if (buf[0] < limit) return buf[0] % bound;
  }
}

// 10..99: codes starting with 0 are for the local network, which the app never asks about here.
function randomPrefix() {
  return String(10 + randomUint(ROOM_SHARD_COUNT));
}

function randomCodeWithPrefix(prefix) {
  return prefix + String(randomUint(10_000)).padStart(4, "0");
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

function roomShardName(code) {
  return `room:${code.slice(0, 2)}`;
}

function rateLimitShardName(ip) {
  let hash = 0x811c9dc5;
  for (let i = 0; i < ip.length; i++) {
    hash ^= ip.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  const bucket = (hash >>> 0) % RATE_LIMIT_SHARD_COUNT;
  return `rl:${String(bucket).padStart(2, "0")}`;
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

async function readValidatedAddr(request, optional = false) {
  const cl = Number(request.headers.get("content-length") || 0);
  if (cl > MAX_BODY_BYTES) return { error: json({ error: "Request too large." }, 413) };
  const text = await readCapped(request, MAX_BODY_BYTES);
  if (text === null) return { error: json({ error: "Request too large." }, 413) };
  return parseAddr(text, optional);
}

function shard(env, name) {
  return env.ROOMS.get(env.ROOMS.idFromName(name));
}

export class RoomDirectory extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.ctx = ctx;
    this.env = env;
    this.sql = ctx.storage.sql;
    this.nextAlarmAt = null;
    this.ipQueues = new Map();
    this.codeQueues = new Map();
    ctx.blockConcurrencyWhile(async () => {
      this.sql.exec(`
        CREATE TABLE IF NOT EXISTS rooms (
          code TEXT PRIMARY KEY,
          endpoint_addr TEXT NOT NULL,
          host_secret TEXT NOT NULL,
          expires_at INTEGER NOT NULL,
          created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_rooms_expires_at
          ON rooms (expires_at);
        CREATE TABLE IF NOT EXISTS rate_limits (
          ip TEXT NOT NULL,
          kind TEXT NOT NULL,
          ts INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_rate_limits_ip_kind_ts
          ON rate_limits (ip, kind, ts);
        CREATE INDEX IF NOT EXISTS idx_rate_limits_ts
          ON rate_limits (ts);
      `);
    });
  }

  prune(now) {
    // Keep expired rows briefly so the host can still rotate or renew with its hostSecret,
    // while lookupRoom enforces expires_at > now.
    this.sql.exec("DELETE FROM rooms WHERE expires_at < ?", now - RETENTION_MS);
    this.sql.exec("DELETE FROM rate_limits WHERE ts < ?", now - CREATE_WINDOW_MS);
  }

  async ensureAlarm(now) {
    if (!this.ctx.storage?.setAlarm) return;
    if (this.nextAlarmAt !== null && this.nextAlarmAt > now) return;
    try {
      if (this.ctx.storage.getAlarm) {
        const existing = await this.ctx.storage.getAlarm();
        // Preserve any existing persisted alarm (future or overdue waiting to run) so writes
        // after a cold start never push back pruning.
        if (existing !== null) {
          this.nextAlarmAt = existing;
          return;
        }
      }
      const when = now + ALARM_INTERVAL_MS;
      await this.ctx.storage.setAlarm(when);
      this.nextAlarmAt = when;
    } catch {
      // Never fail a committed write if alarm scheduling blips; the next write will retry.
    }
  }

  async alarm() {
    this.nextAlarmAt = null;
    const now = Date.now();
    this.prune(now);
    const hasRooms = this.sql.exec("SELECT 1 FROM rooms LIMIT 1").toArray().length > 0;
    const hasLimits = this.sql.exec("SELECT 1 FROM rate_limits LIMIT 1").toArray().length > 0;
    if (hasRooms || hasLimits) {
      await this.ensureAlarm(now);
    }
  }

  enqueueKey(map, key, fn) {
    const prev = map.get(key) || Promise.resolve();
    const run = prev.then(fn, fn);
    const cleanup = () => {
      if (map.get(key) === tail) map.delete(key);
    };
    const tail = run.then(cleanup, cleanup);
    map.set(key, tail);
    return run;
  }

  enqueueIp(ip, fn) {
    return this.enqueueKey(this.ipQueues, ip, fn);
  }

  enqueueCode(code, fn) {
    return this.enqueueKey(this.codeQueues, code, fn);
  }

  hasAnyRooms(now) {
    return this.sql.exec("SELECT 1 FROM rooms WHERE expires_at >= ? LIMIT 1", now - RETENTION_MS).toArray().length > 0;
  }

  countRecent(ip, kind, since) {
    const rows = this.sql
      .exec(
        "SELECT COUNT(*) AS c FROM rate_limits WHERE ip = ? AND kind = ? AND ts >= ?",
        ip,
        kind,
        since,
      )
      .toArray();
    return Number(rows[0]?.c ?? 0);
  }

  allocateCode(now, prefix, excluded = null) {
    for (let attempt = 0; attempt < 32; attempt++) {
      const code = randomCodeWithPrefix(prefix);
      if (excluded && excluded.has(code)) continue;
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

  // Rate-limit RPCs (on `rl:00`..`rl:63`).
  async consumeRateLimit(ip, kind, windowMs, limit) {
    const now = Date.now();
    if (this.countRecent(ip, kind, now - windowMs) >= limit) {
      return { allowed: false };
    }
    this.sql.exec("INSERT INTO rate_limits (ip, kind, ts) VALUES (?, ?, ?)", ip, kind, now);
    await this.ensureAlarm(now);
    return { allowed: true };
  }

  // Serializes lookup admission and miss accounting per IP so concurrent misses cannot bypass the
  // 5/min cap while valid lookups never consume miss quota.
  lookupWithRateLimit(ip, code, checkLegacy) {
    return this.enqueueIp(ip, async () => {
      const start = Date.now();
      if (this.countRecent(ip, "miss", start - MISS_WINDOW_MS) >= MAX_MISSES_PER_IP) {
        return { status: 429 };
      }

      let found = null;
      let legacyEmpty = false;
      if (PREFIX_RE.test(code.slice(0, 2))) {
        const hit = await shard(this.env, roomShardName(code)).lookupRoom(code);
        if (hit.found) {
          found = hit;
        } else if (checkLegacy) {
          const legacy = await shard(this.env, LEGACY_SHARD).lookupRoom(code, true);
          if (legacy.empty) legacyEmpty = true;
          if (legacy.found) found = legacy;
        }
      }

      if (found) {
        return {
          status: 200,
          endpointAddr: found.endpointAddr,
          expiresAt: found.expiresAt,
          legacyEmpty,
        };
      }

      const now = Date.now();
      this.sql.exec("INSERT INTO rate_limits (ip, kind, ts) VALUES (?, ?, ?)", ip, "miss", now);
      await this.ensureAlarm(now);
      return { status: 404, legacyEmpty };
    });
  }

  // Room RPCs (on `room:10`..`room:99`, and fallback reads/rotations on `"global"`).
  async createRoom(prefix, addr, excludedCodes = []) {
    if (!PREFIX_RE.test(prefix)) return { status: 400, error: "Invalid shard prefix." };
    const now = Date.now();
    const excluded = excludedCodes.length ? new Set(excludedCodes) : null;
    const code = this.allocateCode(now, prefix, excluded);
    if (!code) return { status: 503, error: "Could not allocate a join code. Try again." };
    const hostSecret = randomSecret();
    const expiresAt = now + ROOM_TTL_MS;
    this.sql.exec(
      "INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)",
      code,
      addr,
      hostSecret,
      expiresAt,
      now,
    );
    await this.ensureAlarm(now);
    return { status: 201, code, expiresAt, ttlSecs: ROOM_TTL_MS / 1000, hostSecret };
  }

  async insertRoom(prefix, secret, addr, excludedCodes = []) {
    if (!PREFIX_RE.test(prefix)) return { status: 400, error: "Invalid shard prefix." };
    const now = Date.now();
    const excluded = excludedCodes.length ? new Set(excludedCodes) : null;
    const code = this.allocateCode(now, prefix, excluded);
    if (!code) return { status: 503, error: "Could not allocate a join code. Try again." };
    const expiresAt = now + ROOM_TTL_MS;
    this.sql.exec(
      "INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)",
      code,
      addr,
      secret,
      expiresAt,
      now,
    );
    await this.ensureAlarm(now);
    return { status: 200, code, expiresAt, ttlSecs: ROOM_TTL_MS / 1000 };
  }

  async lookupRoom(code, reportEmpty = false) {
    const now = Date.now();
    const rows = this.sql
      .exec(
        "SELECT endpoint_addr, expires_at FROM rooms WHERE code = ? AND expires_at > ?",
        code,
        now,
      )
      .toArray();
    if (rows.length === 0) {
      if (reportEmpty) {
        const hasRooms = this.hasAnyRooms(now);
        if (hasRooms) {
          await this.ensureAlarm(now);
        } else {
          this.prune(now);
        }
        return { found: false, empty: !hasRooms };
      }
      return { found: false };
    }
    if (reportEmpty) await this.ensureAlarm(now);
    return {
      found: true,
      endpointAddr: JSON.parse(String(rows[0].endpoint_addr)),
      expiresAt: Number(rows[0].expires_at),
    };
  }

  // Atomic in-shard rotation: verifies hostSecret, deletes oldCode, and inserts newCode in one turn.
  async rotateRoom(oldCode, secret, newAddr = null, excludedCodes = []) {
    const now = Date.now();
    const rows = this.sql
      .exec(
        "SELECT endpoint_addr, host_secret FROM rooms WHERE code = ? AND expires_at >= ?",
        oldCode,
        now - RETENTION_MS,
      )
      .toArray();
    if (rows.length === 0 || !constantTimeEqual(String(rows[0].host_secret), secret)) {
      return { status: 404, error: "Room not found or unauthorized." };
    }
    const excluded = new Set(excludedCodes);
    excluded.add(oldCode);
    const newCode = this.allocateCode(now, oldCode.slice(0, 2), excluded);
    if (!newCode) return { status: 503, error: "Could not allocate a join code. Try again." };
    const expiresAt = now + ROOM_TTL_MS;
    this.sql.exec("DELETE FROM rooms WHERE code = ?", oldCode);
    this.sql.exec(
      "INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)",
      newCode,
      newAddr ?? String(rows[0].endpoint_addr),
      secret,
      expiresAt,
      now,
    );
    await this.ensureAlarm(now);
    return { status: 200, code: newCode, expiresAt, ttlSecs: ROOM_TTL_MS / 1000 };
  }

  // Serialized cutover rotation for a legacy room in `"global"`: keeps `oldCode` intact until the
  // destination prefix shard (the single allocator for all new codes in that prefix) commits the
  // replacement, so concurrent rotations cannot both succeed, concurrent creates cannot collide,
  // and destination RPC failures leave `oldCode` intact and retryable.
  migrateLegacyRotate(oldCode, secret, newAddr = null) {
    return this.enqueueCode(oldCode, async () => {
      const now = Date.now();
      const rows = this.sql
        .exec(
          "SELECT endpoint_addr, host_secret FROM rooms WHERE code = ? AND expires_at >= ?",
          oldCode,
          now - RETENTION_MS,
        )
        .toArray();
      if (rows.length === 0 || !constantTimeEqual(String(rows[0].host_secret), secret)) {
        const empty = !this.hasAnyRooms(now);
        if (empty) this.prune(now);
        else await this.ensureAlarm(now);
        return { status: 404, error: "Room not found or unauthorized.", empty };
      }
      const prefix = oldCode.slice(0, 2);
      const legacyCodes = this.sql
        .exec(
          "SELECT code FROM rooms WHERE code >= ? AND code <= ? AND expires_at >= ?",
          `${prefix}0000`,
          `${prefix}9999`,
          now - RETENTION_MS,
        )
        .toArray()
        .map((r) => String(r.code));
      const inserted = await shard(this.env, `room:${prefix}`).insertRoom(
        prefix,
        secret,
        newAddr ?? String(rows[0].endpoint_addr),
        legacyCodes,
      );
      if (inserted.status !== 200) {
        return { status: inserted.status, error: inserted.error, empty: false };
      }
      this.sql.exec("DELETE FROM rooms WHERE code = ?", oldCode);
      const empty = !this.hasAnyRooms(Date.now());
      if (empty) this.prune(Date.now());
      else await this.ensureAlarm(Date.now());
      return {
        status: 200,
        code: inserted.code,
        expiresAt: inserted.expiresAt,
        ttlSecs: inserted.ttlSecs,
        empty,
      };
    });
  }

  // Lists retained codes in this shard for one 2-digit prefix using inclusive 6-digit bounds so
  // prefix `"99"` (`"990000"`..`"999999"`) is included accurately.
  async prefixCodes(prefix, reportEmpty = false) {
    const now = Date.now();
    if (reportEmpty) {
      const hasRooms = this.hasAnyRooms(now);
      if (!hasRooms) {
        this.prune(now);
        return { codes: [], empty: true };
      }
      await this.ensureAlarm(now);
    }
    const rows = this.sql
      .exec(
        "SELECT code FROM rooms WHERE code >= ? AND code <= ? AND expires_at >= ?",
        `${prefix}0000`,
        `${prefix}9999`,
        now - RETENTION_MS,
      )
      .toArray();
    return { codes: rows.map((r) => String(r.code)), empty: false };
  }

  renewRoom(code, secret, reportEmpty = false) {
    const run = async () => {
      const now = Date.now();
      const rows = this.sql
        .exec(
          "SELECT host_secret FROM rooms WHERE code = ? AND expires_at >= ?",
          code,
          now - RETENTION_MS,
        )
        .toArray();
      if (rows.length === 0 || !constantTimeEqual(String(rows[0].host_secret), secret)) {
        if (reportEmpty) {
          const empty = !this.hasAnyRooms(now);
          if (empty) this.prune(now);
          else await this.ensureAlarm(now);
          return { status: 404, empty };
        }
        return { status: 404 };
      }
      const expiresAt = now + ROOM_TTL_MS;
      this.sql.exec("UPDATE rooms SET expires_at = ? WHERE code = ?", expiresAt, code);
      await this.ensureAlarm(now);
      return { status: 200, expiresAt, ttlSecs: ROOM_TTL_MS / 1000 };
    };
    return reportEmpty ? this.enqueueCode(code, run) : run();
  }

  deleteRoom(code, secret, reportEmpty = false) {
    const run = async () => {
      const now = Date.now();
      const rows = this.sql
        .exec(
          "SELECT host_secret FROM rooms WHERE code = ? AND expires_at >= ?",
          code,
          now - RETENTION_MS,
        )
        .toArray();
      if (rows.length === 0 || !constantTimeEqual(String(rows[0].host_secret), secret)) {
        if (reportEmpty) {
          const empty = !this.hasAnyRooms(now);
          if (empty) this.prune(now);
          else await this.ensureAlarm(now);
          return { status: 404, empty };
        }
        return { status: 404 };
      }
      this.sql.exec("DELETE FROM rooms WHERE code = ?", code);
      if (reportEmpty) {
        const empty = !this.hasAnyRooms(now);
        if (empty) this.prune(now);
        return { status: 204, empty };
      }
      return { status: 204 };
    };
    return reportEmpty ? this.enqueueCode(code, run) : run();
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

function legacyActive(env) {
  return !drainedLegacyNamespaces.has(env.ROOMS);
}

function noteLegacyEmpty(env, empty) {
  if (empty) drainedLegacyNamespaces.add(env.ROOMS);
}

async function legacyExcluded(env, prefix) {
  if (!legacyActive(env)) return [];
  const res = await shard(env, LEGACY_SHARD).prefixCodes(prefix, true);
  noteLegacyEmpty(env, res.empty);
  return res.codes;
}

async function consumeRateLimit(env, ip, kind, windowMs, limit) {
  try {
    const res = await shard(env, rateLimitShardName(ip)).consumeRateLimit(ip, kind, windowMs, limit);
    if (res && res.allowed === true) return { ok: true, allowed: true };
    if (res && res.allowed === false) return { ok: true, allowed: false };
    return { ok: false, allowed: false };
  } catch {
    return { ok: false, allowed: false };
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (request.method === "GET" && url.pathname === "/health") {
      return json({ ok: true });
    }

    const ip = clientKey(request);

    if (request.method === "POST" && url.pathname === "/rooms") {
      const body = await readValidatedAddr(request, false);
      if (body.error) return body.error;
      const rl = await consumeRateLimit(env, ip, "create", CREATE_WINDOW_MS, MAX_CREATES_PER_IP);
      if (!rl.ok) return json({ error: "Rate limiter unavailable. Try again shortly." }, 503);
      if (!rl.allowed) {
        return json({ error: "Too many share rooms created. Try again shortly." }, 429, {
          "retry-after": "60",
        });
      }
      const prefix = randomPrefix();
      const excluded = await legacyExcluded(env, prefix);
      const res = await shard(env, `room:${prefix}`).createRoom(prefix, body.addr, excluded);
      if (res.status !== 201) return json({ error: res.error }, res.status);
      return json(
        { code: res.code, expiresAt: res.expiresAt, ttlSecs: res.ttlSecs, hostSecret: res.hostSecret },
        201,
      );
    }

    const rotateMatch = url.pathname.match(/^\/rooms\/(\d{6})\/rotate$/);
    if (request.method === "POST" && rotateMatch) {
      const oldCode = rotateMatch[1];
      const secret = bearerToken(request);
      if (!secret) return json({ error: "Missing host authorization." }, 401);
      const body = await readValidatedAddr(request, true);
      if (body.error) return body.error;
      const oldPrefix = oldCode.slice(0, 2);
      if (!PREFIX_RE.test(oldPrefix)) {
        return json({ error: "Room not found or unauthorized." }, 404);
      }
      const excluded = await legacyExcluded(env, oldPrefix);
      const rotated = await shard(env, `room:${oldPrefix}`).rotateRoom(
        oldCode,
        secret,
        body.addr,
        excluded,
      );
      if (rotated.status === 200) {
        return json({ code: rotated.code, expiresAt: rotated.expiresAt, ttlSecs: rotated.ttlSecs }, 200);
      }
      if (rotated.status !== 404 || !legacyActive(env)) {
        return json({ error: rotated.error }, rotated.status);
      }
      // Cutover fallback: serialize on `"global"` and allocate the replacement on `room:<oldPrefix>`
      // (the single allocator for `oldPrefix`) before deleting `oldCode` from `"global"`.
      const legacy = await shard(env, LEGACY_SHARD).migrateLegacyRotate(
        oldCode,
        secret,
        body.addr,
      );
      noteLegacyEmpty(env, legacy.empty);
      if (legacy.status !== 200) return json({ error: legacy.error }, legacy.status);
      return json({ code: legacy.code, expiresAt: legacy.expiresAt, ttlSecs: legacy.ttlSecs }, 200);
    }

    const renewMatch = url.pathname.match(/^\/rooms\/(\d{6})\/renew$/);
    if (request.method === "POST" && renewMatch) {
      const code = renewMatch[1];
      const secret = bearerToken(request);
      if (!secret) return json({ error: "Missing host authorization." }, 401);
      if (!PREFIX_RE.test(code.slice(0, 2))) {
        return json({ error: "Room not found or unauthorized." }, 404);
      }
      const res = await shard(env, roomShardName(code)).renewRoom(code, secret);
      if (res.status === 200) return json({ expiresAt: res.expiresAt, ttlSecs: res.ttlSecs }, 200);
      if (legacyActive(env)) {
        const legacy = await shard(env, LEGACY_SHARD).renewRoom(code, secret, true);
        noteLegacyEmpty(env, legacy.empty);
        if (legacy.status === 200) {
          return json({ expiresAt: legacy.expiresAt, ttlSecs: legacy.ttlSecs }, 200);
        }
      }
      return json({ error: "Room not found or unauthorized." }, 404);
    }

    const roomMatch = url.pathname.match(/^\/rooms\/([^/]+)$/);
    if (roomMatch) {
      const code = roomMatch[1];
      if (!CODE_RE.test(code)) {
        const res = json({ error: "Code must be six digits." }, 400);
        return request.method === "GET" ? withCors(request, res) : res;
      }

      if (request.method === "GET") {
        let result;
        try {
          result = await shard(env, rateLimitShardName(ip)).lookupWithRateLimit(
            ip,
            code,
            legacyActive(env),
          );
        } catch {
          return withCors(
            request,
            json({ error: "Rate limiter unavailable. Try again shortly." }, 503),
          );
        }
        if (!result || typeof result.status !== "number") {
          return withCors(
            request,
            json({ error: "Rate limiter unavailable. Try again shortly." }, 503),
          );
        }
        noteLegacyEmpty(env, result.legacyEmpty);
        if (result.status === 429) {
          return withCors(
            request,
            json({ error: "Too many wrong codes. Wait a minute and try again." }, 429, {
              "retry-after": "60",
            }),
          );
        }
        if (result.status === 200) {
          return withCors(
            request,
            json({ endpointAddr: result.endpointAddr, expiresAt: result.expiresAt }, 200),
          );
        }
        return withCors(request, json({ error: "No active share for that code." }, 404));
      }

      if (request.method === "DELETE") {
        const secret = bearerToken(request);
        if (!secret) return json({ error: "Missing host authorization." }, 401);
        if (!PREFIX_RE.test(code.slice(0, 2))) {
          return json({ error: "Room not found or unauthorized." }, 404);
        }
        const res = await shard(env, roomShardName(code)).deleteRoom(code, secret);
        if (res.status === 204) return new Response(null, { status: 204 });
        if (legacyActive(env)) {
          const legacy = await shard(env, LEGACY_SHARD).deleteRoom(code, secret, true);
          noteLegacyEmpty(env, legacy.empty);
          if (legacy.status === 204) return new Response(null, { status: 204 });
        }
        return json({ error: "Room not found or unauthorized." }, 404);
      }
    }

    return json({ error: "Not found." }, 404);
  },
};
