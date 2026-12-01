// Receives explicitly consented rendering reports, stores their files, and files a public
// GitHub issue. Unlike the join worker this one handles document content. The consent dialog
// says that content becomes public; uploads are still capped, validated and rate limited.

const MAX_BODY_BYTES = 45 * 1024 * 1024;
const RETENTION_MS = 30 * 24 * 60 * 60 * 1000;
// The cron runs once a day. Deleting at 29 days keeps the no-later-than-30-days promise even
// for a report stored just after the previous run.
const RETENTION_DELETE_MS = RETENTION_MS - 24 * 60 * 60 * 1000;
const POST_WINDOW_MS = 24 * 60 * 60 * 1000;
const MAX_POSTS_PER_IP = 5;
const MAX_NOTE_CHARS = 1000;
const MAX_DOCUMENT_BYTES = 35 * 1024 * 1024;
const MAX_METADATA_BYTES = 64 * 1024;
const FIXED_LABELS = [
  "render-report",
  "needs-triage",
  "confirmed",
  "wont-fix",
  "word",
  "powerpoint",
  "excel",
  "pdf",
  "markdown",
  "macos",
  "windows",
  "linux",
  "browser",
];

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

function authorized(request, env) {
  return !!env.ADMIN_TOKEN && request.headers.get("Authorization") === `Bearer ${env.ADMIN_TOKEN}`;
}

function idOf(key) {
  const match = /^reports\/([0-9a-f-]{36})\//.exec(key);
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

function u16(view, at) {
  return view.getUint16(at, true);
}

function u32(view, at) {
  return view.getUint32(at, true);
}

/** Reads the uncompressed zip the app sends. Central-directory parsing keeps this honest. */
function unzipStore(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let eocd = -1;
  const first = Math.max(0, bytes.byteLength - 65557);
  for (let at = bytes.byteLength - 22; at >= first; at--) {
    if (u32(view, at) === 0x06054b50) {
      eocd = at;
      break;
    }
  }
  if (eocd < 0) throw new Error("The report zip is incomplete.");
  const count = u16(view, eocd + 10);
  let at = u32(view, eocd + 16);
  const entries = new Map();
  for (let i = 0; i < count; i++) {
    if (u32(view, at) !== 0x02014b50) throw new Error("The report zip is invalid.");
    const compression = u16(view, at + 10);
    const compressed = u32(view, at + 20);
    const nameLength = u16(view, at + 28);
    const extraLength = u16(view, at + 30);
    const commentLength = u16(view, at + 32);
    const local = u32(view, at + 42);
    const name = new TextDecoder().decode(bytes.subarray(at + 46, at + 46 + nameLength));
    if (compression !== 0) throw new Error("The report zip must use stored bytes.");
    if (u32(view, local) !== 0x04034b50) throw new Error("The report zip is invalid.");
    const localName = u16(view, local + 26);
    const localExtra = u16(view, local + 28);
    const start = local + 30 + localName + localExtra;
    if (start + compressed > bytes.byteLength) throw new Error("The report zip is incomplete.");
    entries.set(name, bytes.subarray(start, start + compressed));
    at += 46 + nameLength + extraLength + commentLength;
  }
  return entries;
}

function png(bytes) {
  const magic = [137, 80, 78, 71, 13, 10, 26, 10];
  return bytes.byteLength >= magic.length && magic.every((byte, i) => bytes[i] === byte);
}

async function sha256(bytes) {
  return [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
}

function cleanFileName(name) {
  return String(name || "document").replace(/[\\/"\r\n]/g, "_").slice(0, 120) || "document";
}

function appInfo(kind, extension) {
  const value = `${kind}/${extension}`.toLowerCase();
  if (/(docx|doc|odt|rtf)/.test(value)) return ["Word", "word"];
  if (/(pptx|ppt|odp)/.test(value)) return ["PowerPoint", "powerpoint"];
  if (/(xlsx|xls|ods|csv)/.test(value)) return ["Excel", "excel"];
  if (/(pdf)/.test(value)) return ["PDF", "pdf"];
  return ["Markdown", "markdown"];
}

function platformInfo(platform) {
  if (platform === "macos") return ["macOS", "macos"];
  if (platform === "windows") return ["Windows", "windows"];
  if (platform === "linux") return ["Linux", "linux"];
  return ["Browser", "browser"];
}

function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function plainNote(note) {
  const text = note || "No note provided.";
  const longestRun = Math.max(0, ...(text.match(/`+/g) || []).map((run) => run.length));
  const fence = "`".repeat(Math.max(3, longestRun + 1));
  return `${fence}\n${text}\n${fence}`;
}

function issueBody({ version, os, bytes, note, screenshotUrl, documentUrl }) {
  return `## Writan version\n${version}\n\n## OS\n${os}\n\n## File size\n${formatBytes(bytes)}\n\n## Reporter's note\n${plainNote(note)}\n\n## Screenshot\n![Screenshot](${screenshotUrl})\n\n## File\n[Download the document](${documentUrl})`;
}

async function parseReport(bytes) {
  if (!validZipPrefix(bytes)) throw new Error("Expected a zip report.");
  const entries = unzipStore(bytes);
  const metaBytes = entries.get("report.json");
  const screenshot = entries.get("screenshot.png");
  const documentName = [...entries.keys()].find((name) => /^document\.[A-Za-z0-9]{1,12}$/.test(name));
  const document = documentName ? entries.get(documentName) : null;
  if (!metaBytes || !screenshot || !document) throw new Error("The report zip is missing a required file.");
  if (metaBytes.byteLength > MAX_METADATA_BYTES) throw new Error("The report metadata is too large.");
  if (!png(screenshot)) throw new Error("The report screenshot is not a PNG.");
  const metadata = JSON.parse(new TextDecoder().decode(metaBytes));
  if (metadata.schema !== 1 || metadata.purpose !== "rendering-report") throw new Error("The report metadata is invalid.");
  if (!document.byteLength || document.byteLength > MAX_DOCUMENT_BYTES || metadata.documentBytes !== document.byteLength) throw new Error("The report document is invalid.");
  if (metadata.appVersion !== undefined && (typeof metadata.appVersion !== "string" || !/^[0-9A-Za-z][0-9A-Za-z.+-]{0,39}$/.test(metadata.appVersion))) {
    throw new Error("The report version is invalid.");
  }
  const documentSha256 = await sha256(document);
  if (metadata.documentSha256 && metadata.documentSha256 !== documentSha256) throw new Error("The report document hash is invalid.");
  const extension = documentName.slice(documentName.lastIndexOf(".") + 1).toLowerCase();
  return {
    document,
    screenshot,
    metadata,
    extension,
    documentSha256,
    fileName: cleanFileName(metadata.fileName),
    note: typeof metadata.note === "string" ? metadata.note.slice(0, MAX_NOTE_CHARS) : "",
  };
}

async function directory(env) {
  return env.REPORT_DIRECTORY.get(env.REPORT_DIRECTORY.idFromName("global"));
}

async function postReport(request, env) {
  if (!env.REPORTS_BUCKET || !env.REPORT_DIRECTORY) return reply(request, { error: "Report storage is not configured." }, 503);
  const stub = await directory(env);
  const limited = await stub.fetch(new Request("https://directory/consume", { method: "POST", body: JSON.stringify({ ip: ipOf(request) }) }));
  if (limited.status === 429) return reply(request, { error: "Too many reports from this network." }, 429);
  const { tooLarge, bytes } = await readCappedBody(request);
  if (tooLarge || bytes.byteLength === 0) return reply(request, { error: "Report is too large." }, 413);

  let report;
  try {
    report = await parseReport(bytes);
  } catch (err) {
    return reply(request, { error: err instanceof Error ? err.message : String(err) }, 400);
  }

  const id = crypto.randomUUID();
  const prefix = `reports/${id}/`;
  const documentKey = `${prefix}document.${report.extension}`;
  const screenshotKey = `${prefix}screenshot.png`;
  const zipKey = `${prefix}report.zip`;
  await env.REPORTS_BUCKET.put(documentKey, report.document, {
    httpMetadata: { contentType: "application/octet-stream" },
    customMetadata: { fileName: report.fileName, bytes: String(report.document.byteLength) },
  });
  await env.REPORTS_BUCKET.put(screenshotKey, report.screenshot, { httpMetadata: { contentType: "image/png" } });
  await env.REPORTS_BUCKET.put(zipKey, bytes, {
    httpMetadata: { contentType: "application/zip" },
    customMetadata: { submitted: new Date().toISOString(), bytes: String(bytes.byteLength) },
  });

  const origin = new URL(request.url).origin;
  const documentUrl = `${origin}/reports/${id}/document`;
  const screenshotUrl = `${origin}/reports/${id}/screenshot`;
  const [appTitle, appLabel] = appInfo(report.metadata.kind, report.extension);
  const [osTitle, platformLabel] = platformInfo(report.metadata.platform);
  const body = issueBody({
    version: report.metadata.appVersion || "unknown",
    os: osTitle,
    bytes: report.document.byteLength,
    note: report.note,
    screenshotUrl,
    documentUrl,
  });
  const filed = await stub.fetch(
    new Request("https://directory/file", {
      method: "POST",
      body: JSON.stringify({
        hash: report.documentSha256,
        appTitle,
        appLabel,
        platformTitle: osTitle,
        platformLabel,
        body,
      }),
    }),
  );
  if (!filed.ok) return reply(request, { error: "The report was stored, but the GitHub issue could not be filed." }, 502);
  return reply(request, await filed.json(), 201);
}

async function listAll(env, prefix) {
  const objects = [];
  let cursor;
  do {
    const page = await env.REPORTS_BUCKET.list({ prefix, limit: 1000, cursor });
    objects.push(...page.objects);
    cursor = page.truncated ? page.cursor : undefined;
  } while (cursor);
  return objects;
}

async function listReports(request, env) {
  const objects = await listAll(env, "reports/");
  const reports = new Map();
  for (const obj of objects) {
    const id = idOf(obj.key);
    if (!id) continue;
    const current = reports.get(id) || { id, size: 0, uploaded: obj.uploaded };
    current.size += obj.size;
    if (new Date(obj.uploaded) > new Date(current.uploaded)) current.uploaded = obj.uploaded;
    reports.set(id, current);
  }
  return reply(request, { reports: [...reports.values()].sort((a, b) => new Date(b.uploaded) - new Date(a.uploaded)) });
}

function objectResponse(request, stored, type, downloadName) {
  const headers = { "Content-Type": type, ...cors(request) };
  if (downloadName) {
    const fallback = downloadName.replace(/[^\x20-\x7e]/g, "_");
    let encoded = fallback;
    try {
      encoded = encodeURIComponent(downloadName);
    } catch {
      // A lone surrogate cannot be percent-encoded; the ASCII fallback is still a valid name.
    }
    headers["Content-Disposition"] = `attachment; filename="${fallback}"; filename*=UTF-8''${encoded}`;
  }
  return new Response(stored.body, { headers });
}

async function publicReportObject(request, env, id, part) {
  const keys = { document: null, screenshot: null, zip: `reports/${id}/report.zip` };
  if (!keys.zip) return reply(request, { error: "Not found." }, 404);
  if (part === "screenshot") keys.screenshot = `reports/${id}/screenshot.png`;
  if (part === "document") {
    const objects = await listAll(env, `reports/${id}/document.`);
    if (!objects.length) return reply(request, { error: "Not found." }, 404);
    keys.document = objects[0].key;
  }
  const key = keys[part];
  const stored = key ? await env.REPORTS_BUCKET.get(key) : null;
  if (!stored) return reply(request, { error: "Not found." }, 404);
  if (part === "screenshot") return objectResponse(request, stored, "image/png");
  if (part === "zip") return objectResponse(request, stored, "application/zip", `writan-render-report-${id}.zip`);
  const name = stored.customMetadata?.fileName || "document";
  return objectResponse(request, stored, "application/octet-stream", name);
}

async function deleteReport(request, env, id) {
  const objects = await listAll(env, `reports/${id}/`);
  if (!objects.length) return reply(request, { error: "Not found." }, 404);
  await env.REPORTS_BUCKET.delete(objects.map((obj) => obj.key));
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

async function github(env, path, init = {}) {
  const repo = env.GITHUB_REPO || "elijahroizman/writan";
  const res = await fetch(`https://api.github.com/repos/${repo}${path}`, {
    ...init,
    headers: {
      Accept: "application/vnd.github+json",
      Authorization: `Bearer ${env.GITHUB_TOKEN}`,
      "Content-Type": "application/json",
      "User-Agent": "writan-report-worker",
      "X-GitHub-Api-Version": "2022-11-28",
      ...(init.headers || {}),
    },
  });
  return res;
}

async function githubJson(env, path, init = {}) {
  const res = await github(env, path, init);
  if (!res.ok) throw new Error(`GitHub answered ${res.status}.`);
  return res.json();
}

/** Atomic report counter, duplicate detection and rate limiting. */
export class ReportDirectory {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    this.sql = ctx.storage.sql;
    // GitHub calls await outside SQLite. Serialize filings so two copies of a new document
    // cannot both pass duplicate detection and become separate issues.
    this.queue = Promise.resolve();
    ctx.blockConcurrencyWhile(async () => {
      this.sql.exec(`
        CREATE TABLE IF NOT EXISTS counter (id INTEGER PRIMARY KEY, value INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS reports (
          hash TEXT PRIMARY KEY,
          issue_number INTEGER NOT NULL,
          issue_url TEXT NOT NULL,
          created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS rate_limits (ip TEXT NOT NULL, ts INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
      `);
    });
  }

  consume(ip) {
    const now = Date.now();
    this.sql.exec("DELETE FROM rate_limits WHERE ts < ?", now - POST_WINDOW_MS);
    const rows = this.sql.exec("SELECT COUNT(*) AS c FROM rate_limits WHERE ip = ?", ip).toArray();
    if (Number(rows[0]?.c || 0) >= MAX_POSTS_PER_IP) return false;
    this.sql.exec("INSERT INTO rate_limits (ip, ts) VALUES (?, ?)", ip, now);
    return true;
  }

  sweepRateLimits() {
    this.sql.exec("DELETE FROM rate_limits WHERE ts < ?", Date.now() - POST_WINDOW_MS);
  }

  nextCounter() {
    const rows = this.sql.exec("SELECT value FROM counter WHERE id = 1").toArray();
    const value = Number(rows[0]?.value || 0) + 1;
    this.sql.exec("INSERT OR REPLACE INTO counter (id, value) VALUES (1, ?)", value);
    return value;
  }

  async ensureLabels() {
    if (this.sql.exec("SELECT value FROM settings WHERE key = 'labels'").toArray().length) return;
    for (const label of FIXED_LABELS) {
      const existing = await github(this.env, `/labels/${encodeURIComponent(label)}`);
      if (existing.status === 404) {
        const created = await github(this.env, "/labels", { method: "POST", body: JSON.stringify({ name: label, color: "ededed" }) });
        if (!created.ok && created.status !== 422) throw new Error(`GitHub answered ${created.status}.`);
      } else if (!existing.ok) {
        throw new Error(`GitHub answered ${existing.status}.`);
      }
    }
    this.sql.exec("INSERT OR REPLACE INTO settings (key, value) VALUES ('labels', 'ready')");
  }

  async file(input) {
    if (!this.env.GITHUB_TOKEN) return { error: "GitHub is not configured." };
    const allowedApps = new Set(["word", "powerpoint", "excel", "pdf", "markdown"]);
    const allowedPlatforms = new Set(["macos", "windows", "linux", "browser"]);
    if (!/^[0-9a-f]{64}$/.test(input.hash) || !allowedApps.has(input.appLabel) || !allowedPlatforms.has(input.platformLabel) || typeof input.body !== "string") {
      return { error: "Invalid report filing." };
    }
    await this.ensureLabels();
    const existing = this.sql.exec("SELECT issue_number, issue_url FROM reports WHERE hash = ?", input.hash).toArray()[0];
    if (existing) {
      const response = await github(this.env, `/issues/${existing.issue_number}`);
      if (response.status === 404) {
        this.sql.exec("DELETE FROM reports WHERE hash = ?", input.hash);
      } else {
        if (!response.ok) throw new Error(`GitHub answered ${response.status}.`);
        const issue = await response.json();
        if (issue.state === "open") {
          await githubJson(this.env, `/issues/${existing.issue_number}/comments`, { method: "POST", body: JSON.stringify({ body: input.body }) });
          return { duplicate: true, issueNumber: existing.issue_number, issueUrl: existing.issue_url };
        }
        this.sql.exec("DELETE FROM reports WHERE hash = ?", input.hash);
      }
    }
    const count = this.nextCounter();
    const title = `Render report ${String(count).padStart(4, "0")} · ${input.appTitle} · ${input.platformTitle}`;
    const labels = ["render-report", "needs-triage", input.appLabel, input.platformLabel];
    const issue = await githubJson(this.env, "/issues", { method: "POST", body: JSON.stringify({ title, body: input.body, labels }) });
    this.sql.exec("INSERT OR REPLACE INTO reports (hash, issue_number, issue_url, created_at) VALUES (?, ?, ?, ?)", input.hash, issue.number, issue.html_url, Date.now());
    return { duplicate: false, issueNumber: issue.number, issueUrl: issue.html_url, reportNumber: count };
  }

  fileQueued(input) {
    const run = this.queue.then(() => this.file(input));
    this.queue = run.catch(() => {});
    return run;
  }

  async fetch(request) {
    const url = new URL(request.url);
    if (request.method === "POST" && url.pathname === "/consume") {
      const { ip } = await request.json();
      return new Response(null, { status: this.consume(String(ip || "unknown")) ? 204 : 429 });
    }
    if (request.method === "POST" && url.pathname === "/sweep") {
      this.sweepRateLimits();
      return new Response(null, { status: 204 });
    }
    if (request.method === "POST" && url.pathname === "/file") {
      try {
        const result = await this.fileQueued(await request.json());
        return Response.json(result, { status: result.error ? 502 : 200 });
      } catch (err) {
        return Response.json({ error: err instanceof Error ? err.message : String(err) }, 502);
      }
    }
    return Response.json({ error: "Not found." }, 404);
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: cors(request) });
    if (url.pathname === "/health") return reply(request, { ok: true });
    if (url.pathname === "/reports" && request.method === "POST") return postReport(request, env);
    if (url.pathname === "/reports" && request.method === "GET" && authorized(request, env)) return listReports(request, env);
    const object = /^\/reports\/([0-9a-f-]{36})(?:\/(document|screenshot|zip))?$/.exec(url.pathname);
    if (object) {
      if (request.method === "GET" && object[2]) return publicReportObject(request, env, object[1], object[2]);
      if (request.method === "GET" && !object[2]) return publicReportObject(request, env, object[1], "zip");
      if (request.method === "DELETE" && !object[2] && authorized(request, env)) return deleteReport(request, env, object[1]);
    }
    return reply(request, { error: "Not found." }, 404);
  },
  async scheduled(_event, env, ctx) {
    const run = (async () => {
      try {
        await expire(env);
      } finally {
        if (env.REPORT_DIRECTORY) {
          const stub = await directory(env);
          await stub.fetch(new Request("https://directory/sweep", { method: "POST" }));
        }
      }
    })();
    ctx.waitUntil(run);
    await run;
  },
};
