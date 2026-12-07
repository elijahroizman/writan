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

// One Durable Object namespace backed by node:sqlite. Like workerd, an RPC call waits for the
// constructor's `blockConcurrencyWhile`. Counts RPC calls, names asked for, alarms set and
// pruning DELETEs.
function createEnv() {
  const db = new DatabaseSync(":memory:");
  const counts = { rpc: 0, setAlarm: 0, deleteScans: 0 };
  const names = new Set();
  let alarmAt = null;
  let instance = null;
  let ready = null;
  let env;
  const sql = {
    exec(query, ...params) {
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
      stmt.run(...params);
      return { toArray: () => [] };
    },
  };
  const storage = {
    sql,
    async getAlarm() {
      return alarmAt;
    },
    async setAlarm(when) {
      counts.setAlarm++;
      alarmAt = when;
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
  assert.equal(shard.alarmAt % HOUR, 0);
  assert.ok(shard.alarmAt >= before + 10 * 60 * 1000 + DAY);
  assert.ok(shard.alarmAt <= Date.now() + 10 * 60 * 1000 + DAY + HOUR);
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

  // Pruning uses the indexes.
  const plan = (q) =>
    db.prepare(`EXPLAIN QUERY PLAN ${q}`).all(Date.now()).map((r) => r.detail).join(" ");
  assert.match(plan("DELETE FROM rooms WHERE expires_at < ?"), /idx_rooms_expires_at/);
  assert.match(plan("DELETE FROM rate_limits WHERE ts < ?"), /idx_rate_limits_ts/);
  assert.match(db.prepare("EXPLAIN QUERY PLAN SELECT MIN(expires_at) FROM rooms").all().map((r) => r.detail).join(" "), /idx_rooms_expires_at/);

  // The alarm deletes rooms a day past their end and old events, then sets the next alarm for the
  // oldest room left.
  const ancient = Date.now() - 2 * DAY;
  db.prepare("UPDATE rooms SET expires_at = ? WHERE code = ?").run(ancient, created.code);
  db.prepare("UPDATE rate_limits SET ts = ?").run(ancient);
  await shard.fireAlarm();
  assert.equal(db.prepare("SELECT COUNT(*) AS c FROM rooms WHERE code = ?").get(created.code).c, 0);
  assert.equal(db.prepare("SELECT COUNT(*) AS c FROM rate_limits").get().c, 0);
  const oldest = db.prepare("SELECT MIN(expires_at) AS t FROM rooms").get().t;
  assert.equal(shard.alarmAt, Math.ceil((oldest + DAY) / HOUR) * HOUR);

  // With only rate-limit events left, the alarm is for when the oldest of them goes.
  db.exec("DELETE FROM rooms");
  const missAt = Date.now();
  db.prepare("INSERT INTO rate_limits (ip, kind, ts) VALUES ('x', 'miss', ?)").run(missAt);
  await shard.fireAlarm();
  assert.equal(shard.alarmAt, Math.ceil((missAt + 10 * 60 * 1000) / HOUR) * HOUR);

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
  assert.equal(shard.alarmAt, Math.ceil((now + 60_000 + DAY) / HOUR) * HOUR);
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
