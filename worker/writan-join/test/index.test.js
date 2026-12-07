import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";
import { DatabaseSync } from "node:sqlite";

// Minimal Cloudflare Workers `DurableObject` base class shim for direct `node --test` runs.
registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "cloudflare:workers") {
      return { url: "cloudflare:workers", shortCircuit: true };
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url === "cloudflare:workers") {
      return {
        format: "module",
        shortCircuit: true,
        source: "export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }",
      };
    }
    return nextLoad(url, context);
  },
});

const mod = await import("../src/index.js");
const worker = mod.default;
const { RoomDirectory } = mod;

const HOUR = 60 * 60 * 1000;
const DAY = 24 * HOUR;
// The alarm for a row that must stay until `keepUntil`.
const alarmFor = (keepUntil) => Math.ceil((keepUntil + 1) / HOUR) * HOUR;

// One Durable Object namespace backed by node:sqlite. Like workerd, an RPC call waits for the
// constructor's `blockConcurrencyWhile`. Counts RPC calls, names asked for, alarms set, rows
// written and pruning DELETEs. A statement matching `failOn` throws, to test rollbacks.
function createEnv() {
  const db = new DatabaseSync(":memory:");
  const counts = { rpc: 0, setAlarm: 0, deleteAlarm: 0, deleteScans: 0, minScans: 0, rowsWritten: 0 };
  const faults = { failOn: null };
  const names = new Set();
  let alarmAt = null;
  let instance = null;
  let ready = null;
  let env;
  const sql = {
    exec(query, ...params) {
      if (faults.failOn && faults.failOn.test(query)) throw new Error("simulated SQL error");
      if (/SELECT MIN\(/i.test(query)) counts.minScans++;
      if (/^\s*DELETE\s+FROM\s+(rooms|rate_limits)\s+WHERE\s+(expires_at|ts)/i.test(query)) {
        counts.deleteScans++;
      }
      const upper = query.trimStart().toUpperCase();
      if (!params.length && !/^(SELECT|EXPLAIN)/.test(upper)) {
        db.exec(query);
        return { toArray: () => [] };
      }
      const stmt = db.prepare(query);
      if (/^(SELECT|EXPLAIN)/.test(upper)) return { toArray: () => stmt.all(...params) };
      counts.rowsWritten += Number(stmt.run(...params).changes);
      return { toArray: () => [] };
    },
  };
  let savepoints = 0;
  const storage = {
    sql,
    transactionSync(fn) {
      const name = `t${savepoints++}`;
      db.exec(`SAVEPOINT ${name}`);
      try {
        const result = fn();
        db.exec(`RELEASE ${name}`);
        return result;
      } catch (e) {
        db.exec(`ROLLBACK TO ${name}`);
        db.exec(`RELEASE ${name}`);
        throw e;
      }
    },
    async getAlarm() {
      return alarmAt;
    },
    async setAlarm(when) {
      counts.setAlarm++;
      alarmAt = when;
    },
    async deleteAlarm() {
      counts.deleteAlarm++;
      alarmAt = null;
    },
  };
  const boot = () => {
    const ctx = {
      storage,
      blockConcurrencyWhile(fn) {
        ready = fn();
        return ready;
      },
    };
    instance = new RoomDirectory(ctx, env);
  };
  const live = async () => {
    if (!instance) boot();
    await ready;
    return instance;
  };
  const stub = new Proxy(
    {},
    {
      get(_, name) {
        if (name === "then") return undefined;
        return async (...args) => {
          counts.rpc++;
          const obj = await live();
          if (typeof obj[name] !== "function") throw new Error(`no RPC method ${String(name)}`);
          return obj[name](...args);
        };
      },
    },
  );
  env = {
    ROOMS: {
      idFromName(name) {
        names.add(name);
        return name;
      },
      get: () => stub,
    },
  };
  return {
    env,
    db,
    counts,
    faults,
    names,
    live,
    evict() {
      instance = null;
    },
    get alarmAt() {
      return alarmAt;
    },
    setAlarmDirect(when) {
      alarmAt = when;
    },
    async fireAlarm() {
      alarmAt = null;
      await (await live()).alarm();
    },
  };
}

function req(path, opts = {}) {
  const headers = new Headers(opts.headers || {});
  if (!headers.has("cf-connecting-ip")) headers.set("cf-connecting-ip", opts.ip || "203.0.113.10");
  return new Request(`https://join.example${path}`, {
    method: opts.method || "GET",
    headers,
    body: opts.body,
  });
}

async function create(env, opts = {}) {
  const res = await worker.fetch(
    req("/rooms", {
      method: "POST",
      ip: opts.ip,
      body: JSON.stringify({ endpointAddr: opts.addr || { node: "host" } }),
    }),
    env,
  );
  assert.equal(res.status, 201);
  return res.json();
}

test("exports only workerd-compatible default handler and RoomDirectory DO class", () => {
  assert.deepEqual(Object.keys(mod).sort(), ["RoomDirectory", "default"]);
});

test("creates, looks up, renews, rotates, and deletes rooms", async () => {
  const { env, counts } = createEnv();

  const health = await worker.fetch(req("/health"), env);
  assert.equal(health.status, 200);
  assert.equal(counts.rpc, 0);

  const created = await create(env, { addr: { node: "host-1", relay: "n0" } });
  assert.match(created.code, /^[1-9]\d{5}$/);
  assert.ok(created.hostSecret.length >= 16);
  assert.equal(created.ttlSecs, 600);

  const getRes = await worker.fetch(
    req(`/rooms/${created.code}`, { headers: { origin: "https://writan.pages.dev" } }),
    env,
  );
  assert.equal(getRes.status, 200);
  assert.equal(getRes.headers.get("access-control-allow-origin"), "https://writan.pages.dev");
  assert.deepEqual((await getRes.json()).endpointAddr, { node: "host-1", relay: "n0" });

  const badRenew = await worker.fetch(
    req(`/rooms/${created.code}/renew`, {
      method: "POST",
      headers: { authorization: "Bearer wrong_secret_1234567890" },
    }),
    env,
  );
  assert.equal(badRenew.status, 404);

  const renewRes = await worker.fetch(
    req(`/rooms/${created.code}/renew`, {
      method: "POST",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    env,
  );
  assert.equal(renewRes.status, 200);

  // Concurrent rotations of the same code: exactly one succeeds, the other gets 404.
  const rotate = (node) =>
    worker.fetch(
      req(`/rooms/${created.code}/rotate`, {
        method: "POST",
        headers: { authorization: `Bearer ${created.hostSecret}` },
        body: JSON.stringify({ endpointAddr: { node } }),
      }),
      env,
    );
  const [rotA, rotB] = await Promise.all([rotate("host-1-a"), rotate("host-1-b")]);
  assert.deepEqual([rotA.status, rotB.status].sort(), [200, 404]);
  const rotated = await (rotA.status === 200 ? rotA : rotB).json();
  assert.match(rotated.code, /^[1-9]\d{5}$/);
  assert.notEqual(rotated.code, created.code);

  // A rotation without a body keeps the address.
  const keep = await worker.fetch(
    req(`/rooms/${rotated.code}/rotate`, {
      method: "POST",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    env,
  );
  assert.equal(keep.status, 200);
  const kept = await keep.json();
  const keptRes = await worker.fetch(req(`/rooms/${kept.code}`, { ip: "198.51.100.1" }), env);
  assert.equal((await keptRes.json()).endpointAddr.node.startsWith("host-1-"), true);

  const oldRes = await worker.fetch(req(`/rooms/${created.code}`, { ip: "198.51.100.2" }), env);
  assert.equal(oldRes.status, 404);

  const delRes = await worker.fetch(
    req(`/rooms/${kept.code}`, {
      method: "DELETE",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    env,
  );
  assert.equal(delRes.status, 204);
  const goneRes = await worker.fetch(req(`/rooms/${kept.code}`, { ip: "198.51.100.4" }), env);
  assert.equal(goneRes.status, 404);
});

test("each request is one call to the one directory object", async () => {
  const { env, counts, names } = createEnv();
  const created = await create(env);
  assert.equal(counts.rpc, 1, "create");

  counts.rpc = 0;
  assert.equal((await worker.fetch(req(`/rooms/${created.code}`), env)).status, 200);
  assert.equal(counts.rpc, 1, "join");

  counts.rpc = 0;
  assert.equal((await worker.fetch(req("/rooms/100000", { ip: "198.51.100.9" }), env)).status, 404);
  assert.equal(counts.rpc, 1, "wrong code");

  counts.rpc = 0;
  const auth = { authorization: `Bearer ${created.hostSecret}` };
  const renew = await worker.fetch(req(`/rooms/${created.code}/renew`, { method: "POST", headers: auth }), env);
  assert.equal(renew.status, 200);
  assert.equal(counts.rpc, 1, "renew");

  counts.rpc = 0;
  const del = await worker.fetch(req(`/rooms/${created.code}`, { method: "DELETE", headers: auth }), env);
  assert.equal(del.status, 204);
  assert.equal(counts.rpc, 1, "delete");

  // The name the first version used, so rooms made before this one still resolve.
  assert.deepEqual([...names], ["global"]);
});

test("rate limits wrong codes and creates per address", async () => {
  const { env } = createEnv();
  const attacker = "203.0.113.99";
  const created = await create(env, { ip: "198.51.100.5" });

  const burst = await Promise.all([
    worker.fetch(req("/rooms/100001", { ip: attacker }), env),
    worker.fetch(req("/rooms/270001", { ip: attacker }), env),
    worker.fetch(req("/rooms/440001", { ip: attacker }), env),
    worker.fetch(req("/rooms/610001", { ip: attacker }), env),
    worker.fetch(req("/rooms/780001", { ip: attacker }), env),
  ]);
  assert.deepEqual(burst.map((r) => r.status), Array(5).fill(404));
  const blocked = await worker.fetch(req(`/rooms/${created.code}`, { ip: attacker }), env);
  assert.equal(blocked.status, 429);
  assert.equal(blocked.headers.get("retry-after"), "60");

  // Right codes never count against an address.
  const fine = await Promise.all(
    Array.from({ length: 15 }, () => worker.fetch(req(`/rooms/${created.code}`, { ip: "198.51.100.6" }), env)),
  );
  assert.deepEqual(fine.map((r) => r.status), Array(15).fill(200));

  // One IPv6 /64 is one address.
  for (let i = 0; i < 5; i++) {
    await worker.fetch(req("/rooms/100002", { ip: `2001:db8:1:2::${i + 1}` }), env);
  }
  const v6 = await worker.fetch(req(`/rooms/${created.code}`, { ip: "2001:db8:1:2:ffff::1" }), env);
  assert.equal(v6.status, 429);

  const creator = "198.51.100.77";
  for (let i = 0; i < 30; i++) await create(env, { ip: creator, addr: { n: i } });
  const tooMany = await worker.fetch(
    req("/rooms", { method: "POST", ip: creator, body: JSON.stringify({ endpointAddr: { n: 31 } }) }),
    env,
  );
  assert.equal(tooMany.status, 429);
});

test("alarm is set for the oldest row's time to go, rounded to the hour, and prunes only then", async () => {
  const shard = createEnv();
  const { env, db, counts } = shard;
  const before = Date.now();
  const created = await create(env);

  // One alarm for the new room, a day after it runs out; the create event doesn't move it.
  assert.equal(counts.setAlarm, 1);
  assert.equal(shard.alarmAt, alarmFor(created.expiresAt + DAY));
  assert.ok(shard.alarmAt > before + 10 * 60 * 1000 + DAY);
  const firstAlarm = shard.alarmAt;

  // More writes don't touch the alarm.
  await create(env, { ip: "198.51.100.30" });
  await worker.fetch(req("/rooms/100000", { ip: "198.51.100.31" }), env);
  await worker.fetch(
    req(`/rooms/${created.code}/renew`, {
      method: "POST",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    env,
  );
  assert.equal(counts.setAlarm, 1);
  assert.equal(shard.alarmAt, firstAlarm);

  // No pruning on the request path.
  assert.equal(counts.deleteScans, 0);

  // A cold start keeps the stored alarm, future or overdue.
  shard.evict();
  await shard.live();
  assert.equal(counts.setAlarm, 1);
  const overdue = Date.now() - 5_000;
  shard.setAlarmDirect(overdue);
  shard.evict();
  await create(env, { ip: "198.51.100.32" });
  assert.equal(shard.alarmAt, overdue);
  assert.equal(counts.setAlarm, 1);

  // Only the alarm prunes, so expiry times have no index to update on every renewal.
  const indexes = db
    .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%'")
    .all()
    .map((r) => r.name);
  assert.deepEqual(indexes, ["idx_rate_limits_ip_kind_ts"]);

  // The alarm deletes rooms a day past their end and old events, then sets the next alarm for the
  // oldest room left.
  const ancient = Date.now() - 2 * DAY;
  db.prepare("UPDATE rooms SET expires_at = ? WHERE code = ?").run(ancient, created.code);
  db.prepare("UPDATE rate_limits SET ts = ?").run(ancient);
  await shard.fireAlarm();
  assert.equal(db.prepare("SELECT COUNT(*) AS c FROM rooms WHERE code = ?").get(created.code).c, 0);
  assert.equal(db.prepare("SELECT COUNT(*) AS c FROM rate_limits").get().c, 0);
  const oldest = db.prepare("SELECT MIN(expires_at) AS t FROM rooms").get().t;
  assert.equal(shard.alarmAt, alarmFor(oldest + DAY));

  // With only rate-limit events left, the alarm is for when the oldest of them goes. `miss` rows
  // are what older versions kept.
  db.exec("DELETE FROM rooms");
  const missAt = Date.now();
  db.prepare("INSERT INTO rate_limits (ip, kind, ts) VALUES ('x', 'miss', ?)").run(missAt);
  await shard.fireAlarm();
  assert.equal(shard.alarmAt, alarmFor(missAt + 10 * 60 * 1000));

  // Nothing left: no alarm.
  db.exec("DELETE FROM rate_limits");
  await shard.fireAlarm();
  assert.equal(shard.alarmAt, null);
});

test("rows written before alarms existed get an alarm on the first start", async () => {
  const shard = createEnv();
  const now = Date.now();
  // The first version's table, without the expiry index, and a room in it.
  shard.db.exec(`
    CREATE TABLE rooms (
      code TEXT PRIMARY KEY, endpoint_addr TEXT NOT NULL, host_secret TEXT NOT NULL,
      expires_at INTEGER NOT NULL, created_at INTEGER NOT NULL
    );
  `);
  shard.db
    .prepare("INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)")
    .run("991234", JSON.stringify({ node: "old" }), "old_secret_0123456789abcdef", now + 60_000, now);

  const res = await worker.fetch(req("/rooms/991234"), shard.env);
  assert.equal(res.status, 200);
  assert.deepEqual((await res.json()).endpointAddr, { node: "old" });
  assert.equal(shard.alarmAt, alarmFor(now + 60_000 + DAY));
  assert.equal(shard.counts.setAlarm, 1);
});

test("rejects bad payloads before calling the object, and fails closed when it's down", async () => {
  const { env, counts } = createEnv();
  const badJson = await worker.fetch(req("/rooms", { method: "POST", body: "not valid json" }), env);
  assert.equal(badJson.status, 400);
  const oversized = await worker.fetch(
    req("/rooms", { method: "POST", body: JSON.stringify({ endpointAddr: { pad: "x".repeat(20_000) } }) }),
    env,
  );
  assert.equal(oversized.status, 413);
  const badCode = await worker.fetch(req("/rooms/12345", { headers: { origin: "http://localhost:5173" } }), env);
  assert.equal(badCode.status, 400);
  assert.equal(badCode.headers.get("access-control-allow-origin"), "http://localhost:5173");
  const noAuth = await worker.fetch(req("/rooms/123456/renew", { method: "POST" }), env);
  assert.equal(noAuth.status, 401);
  assert.equal(counts.rpc, 0);

  const brokenEnv = {
    ROOMS: {
      idFromName: (n) => n,
      get: () => ({
        lookup: async () => {
          throw new Error("object reset");
        },
      }),
    },
  };
  const down = await worker.fetch(req("/rooms/123456", { headers: { origin: "https://writan.pages.dev" } }), brokenEnv);
  assert.equal(down.status, 503);
  assert.equal(down.headers.get("access-control-allow-origin"), "https://writan.pages.dev");
  const createDown = await worker.fetch(
    req("/rooms", { method: "POST", body: JSON.stringify({ endpointAddr: { a: 1 } }) }),
    brokenEnv,
  );
  assert.equal(createDown.status, 503);
});

test("an alarm never comes back for the moment it fired", async () => {
  const shard = createEnv();
  const realNow = Date.now;
  const at = Math.ceil(realNow() / HOUR) * HOUR + 5 * HOUR;
  try {
    // A room that must stay until exactly the hour, and the alarm firing on that hour.
    Date.now = () => at - DAY - 10 * 60 * 1000;
    await create(shard.env);
    shard.db.prepare("UPDATE rooms SET expires_at = ?").run(at - DAY);
    shard.db.exec("DELETE FROM rate_limits");
    Date.now = () => at;
    await shard.fireAlarm();
    // The room stays this millisecond, so the next alarm is the next hour, not this one.
    assert.equal(shard.db.prepare("SELECT COUNT(*) AS c FROM rooms").get().c, 1);
    assert.equal(shard.alarmAt, at + HOUR);
  } finally {
    Date.now = realNow;
  }
});

test("deleting the last room brings the alarm forward to its create event's end", async () => {
  const shard = createEnv();
  const created = await create(shard.env);
  assert.equal(shard.alarmAt, alarmFor(created.expiresAt + DAY));
  const del = await worker.fetch(
    req(`/rooms/${created.code}`, {
      method: "DELETE",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    shard.env,
  );
  assert.equal(del.status, 204);
  const ts = shard.db.prepare("SELECT ts FROM rate_limits").get().ts;
  assert.ok(shard.alarmAt >= alarmFor(ts + 10 * 60 * 1000));
  assert.ok(shard.alarmAt <= alarmFor(Date.now() + 10 * 60 * 1000));
  const realNow = Date.now;
  const fireAt = shard.alarmAt;
  try {
    Date.now = () => fireAt;
    await shard.fireAlarm();
  } finally {
    Date.now = realNow;
  }
  assert.equal(shard.db.prepare("SELECT COUNT(*) AS c FROM rate_limits").get().c, 0);
  assert.equal(shard.alarmAt, null);

  // With the create event already pruned, deleting the last room cancels the alarm.
  const again = await create(shard.env);
  shard.db.exec("DELETE FROM rate_limits");
  await worker.fetch(
    req(`/rooms/${again.code}`, {
      method: "DELETE",
      headers: { authorization: `Bearer ${again.hostSecret}` },
    }),
    shard.env,
  );
  assert.equal(shard.alarmAt, null);
  assert.equal(shard.counts.deleteAlarm, 1);
});

test("a delete reads no whole table, and puts back a lost alarm", async () => {
  const shard = createEnv();
  const a = await create(shard.env);
  const b = await create(shard.env, { ip: "198.51.100.40" });
  const alarm = shard.alarmAt;
  const scans = shard.counts.minScans;
  const del = (room) =>
    worker.fetch(
      req(`/rooms/${room.code}`, {
        method: "DELETE",
        headers: { authorization: `Bearer ${room.hostSecret}` },
      }),
      shard.env,
    );
  assert.equal((await del(a)).status, 204);
  assert.equal(shard.alarmAt, alarm, "a room is left, so the alarm stays");
  assert.equal(shard.counts.minScans, scans);

  // Cloudflare gave up on the alarm; the next delete puts one back, for the next hour, without
  // looking for the oldest row.
  (await shard.live()).alarmAt = null;
  shard.setAlarmDirect(null);
  const before = Date.now();
  assert.equal((await del(b)).status, 204);
  assert.ok(shard.alarmAt >= alarmFor(before) && shard.alarmAt <= alarmFor(Date.now()));
  assert.equal(shard.counts.minScans, scans);
});

const settle = () => new Promise((r) => setImmediate(r));

test("after a failed alarm, requests keep Cloudflare's retry and put one back only when it's gone", async () => {
  const shard = createEnv();
  const created = await create(shard.env);
  const dir = await shard.live();
  const renew = () =>
    worker.fetch(
      req(`/rooms/${created.code}/renew`, {
        method: "POST",
        headers: { authorization: `Bearer ${created.hostSecret}` },
      }),
      shard.env,
    );

  // The first attempt fails and Cloudflare has a retry pending: a renewal and a lookup leave it.
  shard.faults.failOn = /DELETE FROM rooms WHERE expires_at/;
  await assert.rejects(shard.fireAlarm());
  shard.faults.failOn = null;
  const retry = Date.now() + 2_000;
  shard.setAlarmDirect(retry);
  assert.equal((await renew()).status, 200);
  await settle();
  assert.equal((await worker.fetch(req(`/rooms/${created.code}`), shard.env)).status, 200);
  await settle();
  assert.equal(shard.alarmAt, retry);
  assert.equal(dir.alarmAt, retry);
  assert.equal(dir.alarmFailed, true, "asked again until an alarm succeeds");

  // The last retry fails and Cloudflare drops the alarm: the next request puts one back.
  shard.faults.failOn = /DELETE FROM rooms WHERE expires_at/;
  await assert.rejects(shard.fireAlarm());
  shard.faults.failOn = null;
  assert.equal(shard.alarmAt, null);
  const before = Date.now();
  assert.equal((await worker.fetch(req("/rooms/100000", { ip: "198.51.100.50" }), shard.env)).status, 404);
  await settle();
  assert.ok(shard.alarmAt >= alarmFor(before) && shard.alarmAt <= alarmFor(Date.now()));
  assert.equal(dir.alarmAt, shard.alarmAt);
});

test("an alarm whose next alarm can't be stored fails, so Cloudflare retries it", async () => {
  const shard = createEnv();
  await create(shard.env);
  const dir = await shard.live();
  const realSet = dir.ctx.storage.setAlarm;
  dir.ctx.storage.setAlarm = async () => {
    throw new Error("write refused");
  };
  await assert.rejects(shard.fireAlarm());
  dir.ctx.storage.setAlarm = realSet;
  assert.equal(dir.alarmFailed, true);
});

test("a renewal puts back a lost alarm", async () => {
  const shard = createEnv();
  const created = await create(shard.env);
  // Cloudflare gave up on the alarm: none stored, none in memory.
  (await shard.live()).alarmAt = null;
  shard.setAlarmDirect(null);
  const res = await worker.fetch(
    req(`/rooms/${created.code}/renew`, {
      method: "POST",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    shard.env,
  );
  const { expiresAt } = await res.json();
  assert.equal(shard.alarmAt, alarmFor(expiresAt + DAY));
});

test("a timer keeps wrong codes until the newest is a minute old, then forgets them", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const shard = createEnv();
  const dir = await shard.live();
  dir.recordMiss("198.51.100.1", Date.now());
  t.mock.timers.tick(30_000);
  dir.recordMiss("198.51.100.2", Date.now());
  t.mock.timers.tick(40_000);
  assert.equal(dir.misses.size, 2, "the second miss restarted the timer");
  t.mock.timers.tick(25_000);
  assert.equal(dir.misses.size, 0);
  assert.equal(dir.missTimer, null);
});

test("create and rotate write all or nothing", async () => {
  const shard = createEnv();
  shard.faults.failOn = /INSERT INTO rate_limits/;
  const failed = await worker.fetch(
    req("/rooms", { method: "POST", body: JSON.stringify({ endpointAddr: { a: 1 } }) }),
    shard.env,
  );
  assert.equal(failed.status, 503);
  assert.equal(shard.db.prepare("SELECT COUNT(*) AS c FROM rooms").get().c, 0);
  assert.equal(shard.alarmAt, null);

  shard.faults.failOn = null;
  const created = await create(shard.env);
  shard.faults.failOn = /INSERT INTO rooms/;
  const rotated = await worker.fetch(
    req(`/rooms/${created.code}/rotate`, {
      method: "POST",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    shard.env,
  );
  assert.equal(rotated.status, 503);
  shard.faults.failOn = null;
  const still = await worker.fetch(req(`/rooms/${created.code}`), shard.env);
  assert.equal(still.status, 200, "the old code survives a failed rotation");
});

test("wrong codes write no rows, and a flood of addresses fails closed", async () => {
  const shard = createEnv();
  const created = await create(shard.env);
  const written = shard.counts.rowsWritten;
  for (let i = 0; i < 50; i++) {
    const res = await worker.fetch(req("/rooms/100000", { ip: `198.18.0.${i}` }), shard.env);
    assert.equal(res.status, 404);
  }
  assert.equal(shard.counts.rowsWritten, written);

  // Past the tracker's size, only addresses already tracked may look up; it frees up after a minute.
  const dir = await shard.live();
  const realNow = Date.now;
  try {
    const start = realNow();
    Date.now = () => start;
    for (let i = 0; dir.misses.size < 20_000; i++) dir.recordMiss(`10.${i >> 16}.${(i >> 8) & 255}.${i & 255}`, start);
    const blocked = await worker.fetch(req(`/rooms/${created.code}`, { ip: "203.0.113.200" }), shard.env);
    assert.equal(blocked.status, 429);
    // Until the oldest tracked address's minute has passed.
    assert.match(blocked.headers.get("retry-after"), /^(60|61)$/);
    const tracked = await worker.fetch(req(`/rooms/${created.code}`, { ip: "198.18.0.1" }), shard.env);
    assert.equal(tracked.status, 200);
    Date.now = () => start + 61_000;
    const later = await worker.fetch(req(`/rooms/${created.code}`, { ip: "203.0.113.200" }), shard.env);
    assert.equal(later.status, 200);
    assert.ok(dir.misses.size < 20_000);
  } finally {
    Date.now = realNow;
  }
});

test("a failed alarm write is tried again by the next request", async () => {
  const shard = createEnv();
  let failures = 2;
  const dir = await shard.live();
  const realSet = dir.ctx.storage.setAlarm;
  dir.ctx.storage.setAlarm = async (when) => {
    if (failures > 0) {
      failures--;
      throw new Error("write refused");
    }
    return realSet(when);
  };
  const created = await create(shard.env);
  await new Promise((r) => setImmediate(r));
  assert.equal(dir.alarmAt, null);
  assert.equal(dir.alarmFailed, true);
  // The next request tries again, and fails again.
  await worker.fetch(req(`/rooms/${created.code}`), shard.env);
  await new Promise((r) => setImmediate(r));
  assert.equal(dir.alarmAt, null);
  // Writes work again: a lookup puts the alarm back.
  const before = Date.now();
  await worker.fetch(req(`/rooms/${created.code}`), shard.env);
  await new Promise((r) => setImmediate(r));
  assert.ok(shard.alarmAt >= alarmFor(before) && shard.alarmAt <= alarmFor(Date.now()));
  assert.equal(dir.alarmAt, shard.alarmAt);
});

test("a stored alarm left by a failed last retry is asked about again until it's gone", async () => {
  const shard = createEnv();
  await create(shard.env);
  const dir = await shard.live();
  const lookup = async () => {
    await worker.fetch(req("/rooms/100000", { ip: "198.51.100.60" }), shard.env);
    await settle();
  };
  shard.faults.failOn = /DELETE FROM rooms WHERE expires_at/;
  await assert.rejects(shard.fireAlarm());
  shard.faults.failOn = null;
  // The last retry's time is still stored when a request comes.
  const stale = Date.now() - 1_000;
  shard.setAlarmDirect(stale);
  await lookup();
  assert.equal(dir.alarmAt, stale);
  assert.equal(dir.alarmFailed, true);
  // Cloudflare drops it: the next request puts one back.
  shard.setAlarmDirect(null);
  const before = Date.now();
  await lookup();
  assert.ok(shard.alarmAt >= alarmFor(before) && shard.alarmAt <= alarmFor(Date.now()));
  assert.equal(dir.alarmFailed, false);
});

test("a repair that fails is tried again, including a setAlarm that throws at once", async () => {
  const shard = createEnv();
  await create(shard.env);
  const dir = await shard.live();
  const lookup = async () => {
    await worker.fetch(req("/rooms/100000", { ip: "198.51.100.61" }), shard.env);
    await settle();
  };
  shard.faults.failOn = /DELETE FROM rooms WHERE expires_at/;
  await assert.rejects(shard.fireAlarm());
  // The existence check fails once.
  shard.faults.failOn = /SELECT 1 FROM rooms/;
  await lookup();
  assert.equal(dir.alarmFailed, true);
  shard.faults.failOn = null;
  // setAlarm throws instead of rejecting.
  const realSet = dir.ctx.storage.setAlarm;
  dir.ctx.storage.setAlarm = () => {
    throw new Error("write refused");
  };
  await lookup();
  assert.equal(dir.alarmFailed, true);
  assert.equal(dir.alarmAt, null);
  dir.ctx.storage.setAlarm = realSet;
  await lookup();
  assert.equal(dir.alarmFailed, false);
  assert.ok(shard.alarmAt !== null);
  assert.equal(dir.alarmAt, shard.alarmAt);
});

test("an alarm long past its time is asked about again", async () => {
  const shard = createEnv();
  await create(shard.env);
  // A restart cached the last retry's time; then Cloudflare dropped it.
  const stale = Date.now() - 11 * 60 * 1000;
  shard.setAlarmDirect(stale);
  shard.evict();
  const dir = await shard.live();
  assert.equal(dir.alarmAt, stale);
  shard.setAlarmDirect(null);
  const before = Date.now();
  await worker.fetch(req("/rooms/100000", { ip: "198.51.100.62" }), shard.env);
  await settle();
  assert.ok(shard.alarmAt >= alarmFor(before) && shard.alarmAt <= alarmFor(Date.now()));
  assert.equal(dir.alarmFailed, false);
});
