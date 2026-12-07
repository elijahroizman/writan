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

function createShardEnv() {
  const shards = new Map();
  let env;
  const makeShard = (name) => {
    const db = new DatabaseSync(":memory:");
    let alarmAt = null;
    let setAlarmCalls = 0;
    let queries = 0;
    let deleteScans = 0;
    const sql = {
      exec(query, ...params) {
        queries++;
        if (/^\s*DELETE\s+FROM\s+(rooms|rate_limits)\s+WHERE\s+(expires_at|ts)/i.test(query)) {
          deleteScans++;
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
      async setAlarm(when) {
        setAlarmCalls++;
        alarmAt = when;
      },
      async getAlarm() {
        return alarmAt;
      },
    };
    const makeInstance = () =>
      new RoomDirectory({ storage, blockConcurrencyWhile: (fn) => fn() }, env);
    const entry = {
      name,
      db,
      storage,
      instance: makeInstance(),
      evict() {
        entry.instance = makeInstance();
      },
      setAlarmDirect(when) {
        alarmAt = when;
      },
      get alarmAt() {
        return alarmAt;
      },
      get setAlarmCalls() {
        return setAlarmCalls;
      },
      resetCounts() {
        queries = 0;
        deleteScans = 0;
      },
      counts() {
        return { queries, deleteScans };
      },
    };
    shards.set(name, entry);
    return entry;
  };

  env = {
    ROOMS: {
      idFromName(name) {
        return name;
      },
      get(id) {
        let entry = shards.get(id);
        if (!entry) entry = makeShard(id);
        return entry.instance;
      },
    },
  };
  return { env, shards, makeShard };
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

test("exports only workerd-compatible default handler and RoomDirectory DO class", () => {
  assert.deepEqual(Object.keys(mod).sort(), ["RoomDirectory", "default"]);
});

test("creates, looks up, renews, rotates atomically, and deletes rooms", async () => {
  const { env, shards } = createShardEnv();

  const health = await worker.fetch(req("/health"), env);
  assert.equal(health.status, 200);
  assert.equal(shards.size, 0);

  const createdRes = await worker.fetch(
    req("/rooms", {
      method: "POST",
      body: JSON.stringify({ endpointAddr: { node: "host-1", relay: "n0" } }),
    }),
    env,
  );
  assert.equal(createdRes.status, 201);
  const created = await createdRes.json();
  assert.match(created.code, /^[1-9]\d{5}$/);
  assert.ok(created.hostSecret.length >= 16);

  const getRes = await worker.fetch(
    req(`/rooms/${created.code}`, {
      headers: { origin: "https://writan.pages.dev" },
    }),
    env,
  );
  assert.equal(getRes.status, 200);
  assert.equal(getRes.headers.get("access-control-allow-origin"), "https://writan.pages.dev");
  const got = await getRes.json();
  assert.deepEqual(got.endpointAddr, { node: "host-1", relay: "n0" });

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
  const [rotA, rotB] = await Promise.all([
    worker.fetch(
      req(`/rooms/${created.code}/rotate`, {
        method: "POST",
        headers: { authorization: `Bearer ${created.hostSecret}` },
        body: JSON.stringify({ endpointAddr: { node: "host-1-a" } }),
      }),
      env,
    ),
    worker.fetch(
      req(`/rooms/${created.code}/rotate`, {
        method: "POST",
        headers: { authorization: `Bearer ${created.hostSecret}` },
        body: JSON.stringify({ endpointAddr: { node: "host-1-b" } }),
      }),
      env,
    ),
  ]);
  assert.deepEqual([rotA.status, rotB.status].sort(), [200, 404]);
  const rotated = await (rotA.status === 200 ? rotA : rotB).json();
  assert.match(rotated.code, /^[1-9]\d{5}$/);
  assert.notEqual(rotated.code, created.code);

  const oldRes = await worker.fetch(req(`/rooms/${created.code}`, { ip: "198.51.100.2" }), env);
  assert.equal(oldRes.status, 404);
  const newRes = await worker.fetch(req(`/rooms/${rotated.code}`, { ip: "198.51.100.3" }), env);
  assert.equal(newRes.status, 200);

  const delRes = await worker.fetch(
    req(`/rooms/${rotated.code}`, {
      method: "DELETE",
      headers: { authorization: `Bearer ${created.hostSecret}` },
    }),
    env,
  );
  assert.equal(delRes.status, 204);
  const goneRes = await worker.fetch(req(`/rooms/${rotated.code}`, { ip: "198.51.100.4" }), env);
  assert.equal(goneRes.status, 404);
});

test("distributes rooms across prefix shards and rate limits across IP buckets", async () => {
  const { env, shards } = createShardEnv();
  const roomShards = new Set();
  for (let i = 0; i < 180; i++) {
    const ip = `192.0.2.${i % 250}`;
    const res = await worker.fetch(
      req("/rooms", {
        method: "POST",
        ip,
        body: JSON.stringify({ endpointAddr: { id: i } }),
      }),
      env,
    );
    assert.equal(res.status, 201);
    const { code } = await res.json();
    roomShards.add(`room:${code.slice(0, 2)}`);
  }
  assert.ok(roomShards.size >= 50, `expected >= 50 room shards, got ${roomShards.size}`);
  const rlShards = [...shards.keys()].filter((k) => k.startsWith("rl:"));
  assert.ok(rlShards.length >= 20, `expected spread across rl buckets, got ${rlShards.length}`);
});

test("serializes per-IP miss accounting across shards while allowing concurrent valid lookups", async () => {
  const { env } = createShardEnv();
  const attacker = "203.0.113.99";

  const created = await (
    await worker.fetch(
      req("/rooms", {
        method: "POST",
        ip: "198.51.100.5",
        body: JSON.stringify({ endpointAddr: { ok: true } }),
      }),
      env,
    )
  ).json();

  // 5 concurrent misses followed by a valid lookup from the same IP: per-IP serialization ensures
  // the 5 misses exhaust quota first and the queued lookup returns 429 instead of reading stale quota.
  const burst = await Promise.all([
    worker.fetch(req("/rooms/100001", { ip: attacker }), env),
    worker.fetch(req("/rooms/270001", { ip: attacker }), env),
    worker.fetch(req("/rooms/440001", { ip: attacker }), env),
    worker.fetch(req("/rooms/610001", { ip: attacker }), env),
    worker.fetch(req("/rooms/780001", { ip: attacker }), env),
    worker.fetch(req(`/rooms/${created.code}`, { ip: attacker }), env),
  ]);
  assert.deepEqual(
    burst.map((r) => r.status),
    [404, 404, 404, 404, 404, 429],
  );

  // 15 concurrent valid lookups from an unblocked IP all return 200 (zero miss quota consumed).
  const concurrent = await Promise.all(
    Array.from({ length: 15 }, () =>
      worker.fetch(req(`/rooms/${created.code}`, { ip: "198.51.100.6" }), env),
    ),
  );
  assert.deepEqual(
    concurrent.map((r) => r.status),
    Array(15).fill(200),
  );

  // Create rate limit (30 per 10 min) holds globally across all room shards.
  const creator = "198.51.100.77";
  for (let i = 0; i < 30; i++) {
    const res = await worker.fetch(
      req("/rooms", {
        method: "POST",
        ip: creator,
        body: JSON.stringify({ endpointAddr: { n: i } }),
      }),
      env,
    );
    assert.equal(res.status, 201);
  }
  const tooMany = await worker.fetch(
    req("/rooms", {
      method: "POST",
      ip: creator,
      body: JSON.stringify({ endpointAddr: { n: 31 } }),
    }),
    env,
  );
  assert.equal(tooMany.status, 429);
});

test("uses SQLite indexes for pruning, preserves future and overdue alarms across cold starts, and prunes in alarm()", async () => {
  const { env, shards } = createShardEnv();
  const created = await (
    await worker.fetch(
      req("/rooms", {
        method: "POST",
        body: JSON.stringify({ endpointAddr: { a: 1 } }),
      }),
      env,
    )
  ).json();

  const roomShard = shards.get(`room:${created.code.slice(0, 2)}`);
  const rlShard = [...shards.values()].find((s) => s.name.startsWith("rl:"));
  assert.ok(roomShard.alarmAt !== null, "room write schedules alarm");
  assert.ok(rlShard.alarmAt !== null, "rate limit write schedules alarm");

  // Cold start with an existing future alarm: must preserve without calling setAlarm again.
  const firstAlarm = roomShard.alarmAt;
  const firstSetCalls = roomShard.setAlarmCalls;
  roomShard.evict();
  assert.equal(
    (
      await worker.fetch(
        req(`/rooms/${created.code}/renew`, {
          method: "POST",
          headers: { authorization: `Bearer ${created.hostSecret}` },
        }),
        env,
      )
    ).status,
    200,
  );
  assert.equal(roomShard.alarmAt, firstAlarm, "cold-start write preserves earlier future alarm");
  assert.equal(roomShard.setAlarmCalls, firstSetCalls);

  // Cold start with an overdue persisted alarm: must NOT push it 10 minutes later.
  const overdue = Date.now() - 5_000;
  roomShard.setAlarmDirect(overdue);
  roomShard.evict();
  assert.equal(
    (
      await worker.fetch(
        req(`/rooms/${created.code}/renew`, {
          method: "POST",
          headers: { authorization: `Bearer ${created.hostSecret}` },
        }),
        env,
      )
    ).status,
    200,
  );
  assert.equal(roomShard.alarmAt, overdue, "cold-start write preserves overdue alarm");
  assert.equal(roomShard.setAlarmCalls, firstSetCalls);

  // Verify EXPLAIN QUERY PLAN uses indexes for both pruning queries.
  const roomPlan = roomShard.db
    .prepare("EXPLAIN QUERY PLAN DELETE FROM rooms WHERE expires_at < ?")
    .all(Date.now())
    .map((r) => r.detail)
    .join(" ");
  const rlPlan = rlShard.db
    .prepare("EXPLAIN QUERY PLAN DELETE FROM rate_limits WHERE ts < ?")
    .all(Date.now())
    .map((r) => r.detail)
    .join(" ");
  assert.match(roomPlan, /idx_rooms_expires_at/);
  assert.match(rlPlan, /idx_rate_limits_ts/);

  // Hot-path GET performs zero table-scan DELETEs.
  roomShard.resetCounts();
  rlShard.resetCounts();
  const res = await worker.fetch(req(`/rooms/${created.code}`), env);
  assert.equal(res.status, 200);
  assert.equal(roomShard.counts().deleteScans, 0);
  assert.equal(rlShard.counts().deleteScans, 0);

  // Backdate rows past retention and verify alarm() prunes them.
  const ancient = Date.now() - 48 * 60 * 60 * 1000;
  roomShard.db.prepare("UPDATE rooms SET expires_at = ? WHERE code = ?").run(ancient, created.code);
  rlShard.db.prepare("UPDATE rate_limits SET ts = ?").run(ancient);
  await roomShard.instance.alarm();
  await rlShard.instance.alarm();
  assert.equal(roomShard.db.prepare("SELECT COUNT(*) AS c FROM rooms").get().c, 0);
  assert.equal(rlShard.db.prepare("SELECT COUNT(*) AS c FROM rate_limits").get().c, 0);
});

test("preserves legacy global rooms including prefix 99 across cutover, rotates atomically, and stops touching global once drained", async () => {
  const { env, makeShard } = createShardEnv();
  const globalShard = makeShard("global");
  const now = Date.now();
  const secret = "legacy_secret_0123456789abcdef";
  globalShard.db
    .prepare("INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)")
    .run("991234", JSON.stringify({ node: "legacy-99" }), secret, now + 600_000, now);

  // Inclusive prefix bounds find prefix `"99"` accurately (not broken by `"1000000" < "990000"`).
  const excluded99 = await globalShard.instance.prefixCodes("99", true);
  assert.deepEqual(excluded99.codes, ["991234"]);
  assert.equal(excluded99.empty, false);

  // Lookup & renew find the legacy room in `"global"`.
  const getRes = await worker.fetch(req("/rooms/991234"), env);
  assert.equal(getRes.status, 200);
  assert.deepEqual((await getRes.json()).endpointAddr, { node: "legacy-99" });
  assert.ok(globalShard.alarmAt !== null, "touching legacy room arms global alarm");

  const renewRes = await worker.fetch(
    req("/rooms/991234/renew", {
      method: "POST",
      headers: { authorization: `Bearer ${secret}` },
    }),
    env,
  );
  assert.equal(renewRes.status, 200);

  // Destination RPC failure during legacy rotation keeps the old code intact and retryable.
  const room99 = makeShard("room:99");
  const origInsert = room99.instance.insertRoom.bind(room99.instance);
  room99.instance.insertRoom = async () => {
    throw new Error("simulated RPC error");
  };
  await assert.rejects(
    worker.fetch(
      req("/rooms/991234/rotate", {
        method: "POST",
        headers: { authorization: `Bearer ${secret}` },
      }),
      env,
    ),
  );
  const stillLive = await worker.fetch(req("/rooms/991234"), env);
  assert.equal(stillLive.status, 200, "failed destination RPC leaves legacy room intact");
  room99.instance.insertRoom = origInsert;

  // Concurrent rotations of legacy room: serialized on `"global"`, allocated on `room:99`, exactly one succeeds.
  const [rotA, rotB] = await Promise.all([
    worker.fetch(
      req("/rooms/991234/rotate", {
        method: "POST",
        headers: { authorization: `Bearer ${secret}` },
        body: JSON.stringify({ endpointAddr: { node: "rotated-legacy" } }),
      }),
      env,
    ),
    worker.fetch(
      req("/rooms/991234/rotate", {
        method: "POST",
        headers: { authorization: `Bearer ${secret}` },
        body: JSON.stringify({ endpointAddr: { node: "rotated-legacy-2" } }),
      }),
      env,
    ),
  ]);
  assert.deepEqual([rotA.status, rotB.status].sort(), [200, 404]);
  const rotated = await (rotA.status === 200 ? rotA : rotB).json();
  assert.match(rotated.code, /^99\d{4}$/);
  assert.notEqual(rotated.code, "991234");
  assert.equal(globalShard.db.prepare("SELECT COUNT(*) AS c FROM rooms").get().c, 0);

  // New code lives in `room:99`, and `"global"` is no longer queried once drained.
  globalShard.resetCounts();
  const afterRes = await worker.fetch(req(`/rooms/${rotated.code}`), env);
  assert.equal(afterRes.status, 200);
  assert.equal(globalShard.counts().queries, 0, "drained global DO is not touched on subsequent requests");

  // Concurrent legacy rotate vs DELETE: force DELETE to arrive while rotation is suspended at
  // the destination shard, and simulate a transient destination `setAlarm` failure. Rotation must
  // finish cleanly (200) while DELETE waits and observes 404.
  const { env: env2, makeShard: makeShard2 } = createShardEnv();
  const g2 = makeShard2("global");
  g2.db
    .prepare("INSERT INTO rooms (code, endpoint_addr, host_secret, expires_at, created_at) VALUES (?, ?, ?, ?, ?)")
    .run("881234", JSON.stringify({ node: "legacy-88" }), secret, now + 600_000, now);
  const r88 = makeShard2("room:88");
  let alarmAttempts = 0;
  r88.storage.setAlarm = async () => {
    alarmAttempts++;
    throw new Error("transient alarm error");
  };
  let atDestination;
  const reachedDestination = new Promise((resolve) => {
    atDestination = resolve;
  });
  let releaseDestination;
  const allowDestination = new Promise((resolve) => {
    releaseDestination = resolve;
  });
  const realInsert88 = r88.instance.insertRoom.bind(r88.instance);
  r88.instance.insertRoom = async (...args) => {
    atDestination();
    await allowDestination;
    return realInsert88(...args);
  };
  const rotPromise = worker.fetch(
    req("/rooms/881234/rotate", {
      method: "POST",
      headers: { authorization: `Bearer ${secret}` },
    }),
    env2,
  );
  await reachedDestination;
  const delPromise = worker.fetch(
    req("/rooms/881234", {
      method: "DELETE",
      headers: { authorization: `Bearer ${secret}` },
    }),
    env2,
  );
  releaseDestination();
  const [rRes, dRes] = await Promise.all([rotPromise, delPromise]);
  assert.deepEqual([rRes.status, dRes.status], [200, 404]);
  assert.equal(alarmAttempts, 1, "destination failing setAlarm stub was exercised");
});

test("fails closed when rate limiter RPC fails and rejects invalid/oversized payloads before touching DOs", async () => {
  const { env, shards } = createShardEnv();
  const badJson = await worker.fetch(
    req("/rooms", { method: "POST", body: "not valid json" }),
    env,
  );
  assert.equal(badJson.status, 400);
  assert.equal(shards.size, 0);

  const oversized = await worker.fetch(
    req("/rooms", {
      method: "POST",
      body: JSON.stringify({ endpointAddr: { pad: "x".repeat(20_000) } }),
    }),
    env,
  );
  assert.equal(oversized.status, 413);
  assert.equal(shards.size, 0);

  // Broken rate-limit DO (e.g., version skew missing RPC method) fails closed with 503.
  const brokenEnv = {
    ROOMS: {
      idFromName: (n) => n,
      get: () => ({}),
    },
  };
  const createDenied = await worker.fetch(
    req("/rooms", {
      method: "POST",
      body: JSON.stringify({ endpointAddr: { a: 1 } }),
    }),
    brokenEnv,
  );
  assert.equal(createDenied.status, 503);
  const getDenied = await worker.fetch(req("/rooms/123456"), brokenEnv);
  assert.equal(getDenied.status, 503);

  // A failing room lookup inside `lookupWithRateLimit` returns 503 with zero unhandled rejections.
  const { env: failEnv, makeShard } = createShardEnv();
  const brokenRoom = makeShard("room:55");
  brokenRoom.instance.lookupRoom = async () => {
    throw new Error("room shard error");
  };
  let unhandled = 0;
  const onUnhandled = () => {
    unhandled++;
  };
  process.on("unhandledRejection", onUnhandled);
  try {
    const failed = await worker.fetch(req("/rooms/551234", { ip: "198.51.100.88" }), failEnv);
    assert.equal(failed.status, 503);
    await new Promise((r) => setTimeout(r, 10));
    assert.equal(unhandled, 0, "failed room lookup must not leak an unhandled rejection");
  } finally {
    process.off("unhandledRejection", onUnhandled);
  }
});
