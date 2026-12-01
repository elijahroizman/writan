// Receives explicitly consented rendering reports: one zip holding the document, a screenshot
// and a small metadata file. Unlike the join worker this one stores document content, so every
// write has to come from the app's report dialog; report bodies are capped, rate limited and
// removed after RETENTION_MS.

const MAX_BODY_BYTES = 45 * 1024 * 1024;
const RETENTION_MS = 30 * 24 * 60 * 60 * 1000;
// The cron runs once a day. Deleting at 29 days keeps the public no-later-than-30-days
// promise even for a report stored just after the previous run.
const RETENTION_DELETE_MS = RETENTION_MS - 24 * 60 * 60 * 1000;
const POST_WINDOW_MS = 60 * 60 * 1000;
const MAX_POSTS_PER_IP = 10;

const posts = new Map();

function cors(request) {
  const origin = request.headers.get("Origin") || "";
  const allowed =
    origin === "https://writan.pages.dev" ||
    origin.endsWith(".writan.pages.dev") ||
    /^https?:\/\/(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin);
  const headers = {
    "Access-Control-Allow-Methods": "POST, GET, DELETE, OPTIONS",
    "Access-Control-Allow-Headers": "Content-Type, Authorization",
    "Access-Control-Max-Age": "86400",
    Vary: "Origin",
  };
  // An omitted ACAO header denies the response to a browser caller. Never use the literal
  // string "null": it is a valid opaque origin and would allow sandboxed pages instead.
  if (allowed) headers["Access-Control-Allow-Origin"] = origin;
  return headers;
}

function reply(request, body, status = 200, headers = {}) {
  return new Response(typeof body === "string" ? body : JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": typeof body === "string" ? "text/plain; charset=utf-8" : "application/json",
      ...cors(request),
      ...headers,
    },
  });
}

function ipOf(request) {
  return request.headers.get("CF-Connecting-IP") || "unknown";
}

function tooMany(ip) {
  const now = Date.now();
  const list = (posts.get(ip) || []).filter((at) => now - at < POST_WINDOW_MS);
  if (list.length >= MAX_POSTS_PER_IP) {
    posts.set(ip, list);
    return true;
  }
  list.push(now);
  posts.set(ip, list);
  // An isolate can live for a long time; don't let one key per network grow it forever.
  if (posts.size > 10000) {
    for (const key of posts.keys()) {
      posts.delete(key);
      if (posts.size <= 5000) break;
    }
  }
  return false;
}

function authorized(request, env) {
  return !!env.ADMIN_TOKEN && request.headers.get("Authorization") === `Bearer ${env.ADMIN_TOKEN}`;
}

function keyId(key) {
  const match = /^reports\/([0-9a-f-]{36})\.zip$/.exec(key);
  return match?.[1] || null;
}

function validZipPrefix(bytes) {
  return bytes.byteLength >= 4 && bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 0x03 && bytes[3] === 0x04;
}

async function readCappedBody(request) {
  const length = Number(request.headers.get("Content-Length") || 0);
  if (length > MAX_BODY_BYTES) return { tooLarge: true, bytes: null };
  if (!request.body) return { tooLarge: false, bytes: new Uint8Array(0) };
  const reader = request.body.getReader();
  const chunks = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > MAX_BODY_BYTES) {
      await reader.cancel().catch(() => {});
      return { tooLarge: true, bytes: null };
    }
    chunks.push(value);
  }
  const bytes = new Uint8Array(total);
  let at = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, at);
    at += chunk.byteLength;
  }
  return { tooLarge: false, bytes };
}

async function postReport(request, env) {
  if (!env.REPORTS_BUCKET) return reply(request, { error: "Report storage is not configured." }, 503);
  if (tooMany(ipOf(request))) return reply(request, { error: "Too many reports from this network." }, 429);
  const { tooLarge, bytes } = await readCappedBody(request);
  if (tooLarge || bytes.byteLength === 0) return reply(request, { error: "Report is too large." }, 413);
  if (!validZipPrefix(bytes)) return reply(request, { error: "Expected a zip report." }, 400);
  const id = crypto.randomUUID();
  const key = `reports/${id}.zip`;
  await env.REPORTS_BUCKET.put(key, bytes, {
    httpMetadata: { contentType: "application/zip" },
    customMetadata: { submitted: new Date().toISOString(), bytes: String(bytes.byteLength) },
  });
  return reply(request, { id }, 201);
}

async function listAll(env) {
  const objects = [];
  let cursor;
  do {
    const page = await env.REPORTS_BUCKET.list({ prefix: "reports/", limit: 1000, cursor });
    objects.push(...page.objects);
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
  return objects;
}

async function listReports(request, env) {
  const objects = await listAll(env);
  objects.sort((a, b) => new Date(b.uploaded).getTime() - new Date(a.uploaded).getTime());
  return reply(request, {
    reports: objects.map((obj) => ({
      id: keyId(obj.key),
      key: obj.key,
      size: obj.size,
      uploaded: obj.uploaded,
    })),
  });
}

async function getReport(request, env, id) {
  const stored = await env.REPORTS_BUCKET.get(`reports/${id}.zip`);
  if (!stored) return reply(request, { error: "Not found." }, 404);
  return new Response(stored.body, {
    headers: {
      "Content-Type": "application/zip",
      "Content-Disposition": `attachment; filename="writan-render-report-${id}.zip"`,
      ...cors(request),
    },
  });
}

async function deleteReport(request, env, id) {
  const stored = await env.REPORTS_BUCKET.get(`reports/${id}.zip`);
  if (!stored) return reply(request, { error: "Not found." }, 404);
  await env.REPORTS_BUCKET.delete(`reports/${id}.zip`);
  return reply(request, { deleted: id });
}

async function expire(env) {
  if (!env.REPORTS_BUCKET) return;
  const cutoff = Date.now() - RETENTION_DELETE_MS;
  let cursor;
  do {
    const page = await env.REPORTS_BUCKET.list({ prefix: "reports/", limit: 1000, cursor });
    const old = page.objects.filter((obj) => new Date(obj.uploaded).getTime() < cutoff);
    if (old.length) await env.REPORTS_BUCKET.delete(old.map((obj) => obj.key));
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: cors(request) });
    if (url.pathname === "/health") return reply(request, { ok: true });
    if (url.pathname === "/reports" && request.method === "POST") return postReport(request, env);
    if (url.pathname === "/reports" && request.method === "GET" && authorized(request, env)) return listReports(request, env);
    const match = /^\/reports\/([0-9a-f-]{36})$/.exec(url.pathname);
    if (match && authorized(request, env)) {
      if (request.method === "GET") return getReport(request, env, match[1]);
      if (request.method === "DELETE") return deleteReport(request, env, match[1]);
    }
    return reply(request, { error: "Not found." }, 404);
  },
  async scheduled(_event, env, ctx) {
    ctx.waitUntil(expire(env));
  },
};
