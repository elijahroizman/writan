// Shared setup for the stress scripts: a browser on a VITE_TEST_HOOKS build with a fake Tauri
// bridge, so app-only code (saving, autosave, the close prompt, opening links) runs for real.
//
// Paths the app opens are real paths on this machine: read_file serves them from disk. Writes go
// to an in-memory overlay (window.__fake.files) that later reads see; nothing on disk changes.
// window.__fake.failWrite = 'message' makes every write_file reject with that message.
import { chromium, webkit } from 'playwright'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

export const BASE = process.env.WRITAN_URL ?? 'http://localhost:1420/'
export const ENGINE = process.env.ENGINE ?? 'chromium'
/** SLOWDOWN=6 runs the page as on a computer six times slower, to see what a test does on a busy one (Chromium only). */
const SLOWDOWN = Number(process.env.SLOWDOWN) || 1
export const TMP = join(tmpdir(), 'writan-stress')
mkdirSync(TMP, { recursive: true })

function createScopedBrowser(realBrowser) {
  const ownedContexts = new Set()

  async function newContext(options) {
    const context = await realBrowser.newContext(options)
    ownedContexts.add(context)
    context.once('close', () => ownedContexts.delete(context))
    return context
  }

  async function newPage(options) {
    const context = await newContext(options)
    try {
      const page = await context.newPage()
      const closePage = page.close.bind(page)
      page.close = async (...args) => {
        try {
          return await closePage(...args)
        } finally {
          ownedContexts.delete(context)
          await context.close().catch(() => {})
        }
      }
      page.once('close', () => {
        void context.close().catch(() => {})
      })
      return page
    } catch (error) {
      ownedContexts.delete(context)
      await context.close().catch(() => {})
      throw error
    }
  }

  async function close() {
    const contexts = [...ownedContexts]
    ownedContexts.clear()
    await Promise.allSettled(contexts.map((context) => context.close()))
    await realBrowser.close()
  }

  return new Proxy(realBrowser, {
    get(target, prop) {
      if (prop === 'newContext') return newContext
      if (prop === 'newPage') return newPage
      if (prop === 'close') return close
      if (prop === 'contexts') return () => [...ownedContexts]
      const value = Reflect.get(target, prop, target)
      return typeof value === 'function' ? value.bind(target) : value
    },
  })
}

export async function acquireBrowser({ engine = ENGINE, scrollbars = false } = {}) {
  const cdpUrl = engine === 'chromium' && !scrollbars ? process.env.WRITAN_BROWSER_CDP : null
  if (cdpUrl) {
    const realBrowser = await chromium.connectOverCDP(cdpUrl)
    return createScopedBrowser(realBrowser)
  }
  return await (engine === 'webkit' ? webkit : chromium).launch(
    engine === 'webkit'
      ? {}
      : { args: ['--no-sandbox', '--enable-precise-memory-info'], ignoreDefaultArgs: scrollbars ? ['--hide-scrollbars'] : [] },
  )
}

// `scrollbars` shows classic scrollbars, which take room as on a Mac with a mouse or on Windows.
// The inspector shows every block, so tests reach them all; `defaultBlocks` leaves it as people first see it.
// `scale` is 2, as on a Retina Mac, so screenshots are sharp: at 1x a line of the document is 11
// pixels tall and looks faint and blurred on the screen of whoever reads it. SCALE=1 overrides it.
export async function launch({ scale = Number(process.env.SCALE) || 2, viewport = { width: 1400, height: 900 }, tauri = true, init, initArg, scrollbars = false, timezoneId, locale, defaultBlocks = false } = {}) {
  const browser = await acquireBrowser({ engine: ENGINE, scrollbars })
  const context = await browser.newContext({ viewport, deviceScaleFactor: scale, timezoneId, locale })
  const page = await context.newPage()
  if (SLOWDOWN > 1 && ENGINE === 'chromium') await (await context.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: SLOWDOWN })
  page.setDefaultTimeout(15000)
  const logs = []
  page.on('console', (m) => {
    if (['error', 'warning'].includes(m.type())) logs.push(`[${m.type()}] ${m.text().slice(0, 300)}`)
  })
  page.on('pageerror', (e) => logs.push(`[pageerror] ${e.message.slice(0, 300)}${process.env.STACKS ? '\n' + e.stack : ''}`))
  page.on('dialog', (d) => {
    logs.push(`[native-dialog] ${d.type()} ${d.message().slice(0, 100)}`)
    void d.dismiss()
  })
  // Popups are navigations away from the app (window.open in browser mode).
  context.on('page', (p) => logs.push(`[popup] ${p.url()}`))
  await context.route(/\/__fs(?:\?|$|\/)/, async (route) => {
    const url = new URL(route.request().url())
    let filePath = url.searchParams.get('path')
    if (filePath === null) {
      filePath = decodeURIComponent(url.pathname.slice('/__fs'.length))
      if (process.platform === 'win32' && /^\/[A-Za-z]:/.test(filePath)) filePath = filePath.slice(1)
    }
    if (url.searchParams.has('info')) {
      const exists = existsSync(filePath)
      const st = exists ? statSync(filePath) : null
      return route.fulfill({ json: { exists, isDir: !!st?.isDirectory(), size: st?.size ?? 0, modifiedMs: st ? Math.round(st.mtimeMs) : 0 } })
    }
    if (!existsSync(filePath)) return route.fulfill({ status: 404, body: 'missing' })
    return route.fulfill({ body: readFileSync(filePath), contentType: 'application/octet-stream' })
  })
  await page.addInitScript(() => localStorage.getItem('workspace.setupDone') || localStorage.setItem('workspace.setupDone', '2'))
  // Tests save many documents; the GitHub star question (src/lib/starPrompt.ts) has its own test.
  await page.addInitScript(() => localStorage.getItem('writan.starPrompt') || localStorage.setItem('writan.starPrompt', '{"asked":true}'))
  if (tauri) {
    // The webview's own screenshot (src-tauri/src/snapshot.rs), taken here by the browser.
    await context.exposeBinding('__windowSnapshot', async ({ page: from }) => (await from.screenshot({ animations: 'disabled' })).toString('base64'))
    await page.addInitScript(fakeTauri)
  }
  if (defaultBlocks) {
    if (init) await page.addInitScript(init, initArg)
  } else {
    // One script, since separate ones run in no promised order and a test's own settings come first.
    await page.addInitScript({ content: `${typeof init === 'function' ? `(${init})(${JSON.stringify(initArg)})` : (init ?? '')}\n;(${showEveryBlock})()` })
  }
  return { browser, context, page, logs }
}

function showEveryBlock() {
  const saved = JSON.parse(localStorage.getItem('workspace.settings') ?? '{}')
  if (saved.sidebars) return
  const all = { hidden: [] }
  localStorage.setItem('workspace.settings', JSON.stringify({ ...saved, version: 4, sidebars: { docx: all, pptx: all, xlsx: all, pdf: all, md: all } }))
}

/** Types an emoji into the focused field as WebKitGTK does: a composition that ends without having started. */
export const typeEmojiInWebKitGTK = (page, data) =>
  page.evaluate((data) => {
    const field = document.activeElement
    const composed = { data, inputType: 'insertFromComposition', isComposing: true, bubbles: true }
    if (!field.dispatchEvent(new InputEvent('beforeinput', { ...composed, cancelable: true }))) return
    field.setRangeText(data, field.selectionStart, field.selectionEnd, 'end')
    field.dispatchEvent(new InputEvent('input', composed))
    field.dispatchEvent(new CompositionEvent('compositionend', { data, bubbles: true }))
  }, data)

const relayBin = process.env.RELAY_BIN ?? fileURLToPath(new URL(`../../../src-tauri/target/debug/collab-relay${process.platform === 'win32' ? '.exe' : ''}`, import.meta.url))

/** For startRelay: a page with localStorage `workspace.agentsBridgeKey` `agents-test-key` lets agents in. */
export const AGENTS = ['--mcp', 'agents-test-token', '--bridge', 'agents-test-key']

/**
 * Starts a relay for this test alone, on a free port, and stops it when the test's process ends.
 * `share(page)`, before the page loads, makes the page share through it. Build it first:
 *   cd src-tauri && cargo build -p collab-relay
 * `port` takes one it had before, for a relay that comes back.
 * RELAY_BIN=path runs another build. `args` are passed on: with AGENTS it also serves Writan's
 * MCP server for agents at `mcp`, which the page with that bridge key answers.
 */
export async function startRelay(args = [], { port: wanted = 0 } = {}) {
  if (!existsSync(relayBin)) throw new Error(`No relay at ${relayBin}. Run: cd src-tauri && cargo build -p collab-relay`)
  const child = spawn(relayBin, ['--port', String(wanted), ...args], { stdio: [args.includes('--commands') ? 'pipe' : 'ignore', 'pipe', 'inherit'] })
  process.once('exit', () => child.kill('SIGKILL'))
  for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, () => process.exit(1))
  const port = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('The relay didn’t start within 15 seconds')), 15_000)
    let out = ''
    child.stdout.on('data', (chunk) => {
      out += chunk
      const listening = /^Relay listening on ws:\/\/[^:]+:(\d+)\//m.exec(out)
      if (!listening) return
      clearTimeout(timer)
      resolve(Number(listening[1]))
    })
    child.once('error', reject)
    child.once('exit', (code, signal) => reject(new Error(`The relay stopped while starting (${code ?? signal})`)))
  })
  // It mustn't keep the test's process alive.
  child.unref()
  child.stdout.unref()
  child.stdin?.unref()
  const url = `ws://127.0.0.1:${port}`
  const waiting = new Map()
  let commands = 0
  let rest = ''
  child.stdout.on('data', (chunk) => {
    const lines = (rest + chunk).split('\n')
    rest = lines.pop()
    for (const line of lines.filter((l) => l.startsWith('{'))) {
      const { id, ok, error } = JSON.parse(line)
      waiting.get(id)?.({ ok, error })
      waiting.delete(id)
    }
  })
  /** With `--commands`: does what the app's page asks of Rust, and gives `{ ok }` or `{ error }`. */
  const command = (cmd, args = {}) =>
    new Promise((resolve) => {
      const id = ++commands
      waiting.set(id, resolve)
      child.stdin.write(`${JSON.stringify({ ...args, id, cmd })}\n`)
    })
  /** Stops it dead, as when the computer it's on loses power. */
  const kill = () =>
    new Promise((resolve) => {
      child.once('exit', resolve)
      child.kill('SIGKILL')
    })
  return { url, port, command, kill, mcp: `http://127.0.0.1:${port}/mcp/agents-test-token`, share: (page) => page.addInitScript((relay) => localStorage.setItem('workspace.collabRelay', relay), url) }
}

/**
 * Makes a page share as the app does, before it loads: with sessions `relay()` keeps on disk and can go
 * on with, so it needs `--files` and `--commands`. The page's files are real ones. `relay` is asked
 * each time, as the test can stop one and start another. Guests are pages without `tauri` that join
 * with the link. The page's `__native.publish` can be set to an error for codes to fail with.
 */
export async function shareAsApp(context, page, relay) {
  await context.exposeBinding('__relay', (_, cmd, args) => relay().command(cmd, args))
  await context.exposeBinding('__write', (_, path, data) => writeFileSync(path, Buffer.from(data, 'base64')))
  await page.addInitScript(() => {
    const real = window.__TAURI_INTERNALS__.invoke
    const native = (window.__native = { conns: new Map(), last: 0, sessions: new Map(), publish: null, hang: null })
    const ask = async (cmd, args) => {
      const { ok, error } = await window.__relay(cmd, args)
      if (error) throw error
      return ok
    }
    const published = (session) => ({ inviteUrl: `${native.sessions.get(session).url}?token=${native.sessions.get(session).token}`, code: '123456', addresses: [], internet: false, internetError: null })
    const shared = (s) => {
      if (s?.session && s.token) native.sessions.set(s.session, { url: s.localUrl, token: s.token })
      return s
    }
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      switch (cmd) {
        case 'collab_share': {
          const s = await ask('share')
          shared({ ...s, localUrl: `${await window.__relayUrl()}/v1/${s.session}` })
          return { ...s, localUrl: native.sessions.get(s.session).url, ...(args.private ? {} : published(s.session)) }
        }
        case 'collab_publish':
          if (native.publish) throw native.publish
          return published(args.session)
        case 'collab_paused':
          // Slower than going on is, so at a launch the answer can come once it isn't paused any more.
          await new Promise((resolve) => setTimeout(resolve, 100))
          return ask('paused', args)
        case 'collab_resume':
          return shared(await ask('resume', args))
        case 'collab_resume_apart':
          return shared(await ask('resume_apart', args))
        case 'collab_check_paused':
          return ask('check', { days: Number(sessionStorage.getItem('days') ?? 0) })
        case 'collab_answer_paused':
          return ask('answer', args)
        case 'collab_remove':
          await ask('remove', args)
          return { code: '654321', codeError: null }
        case 'collab_connect': {
          const conn = ++native.last
          // As in the app, where a launch goes on with other things until it's there.
          await new Promise((resolve) => setTimeout(resolve, 300))
          const ws = new WebSocket(args.url)
          ws.binaryType = 'arraybuffer'
          await new Promise((resolve, reject) => {
            ws.onopen = resolve
            ws.onerror = () => reject('Couldn’t connect.')
          })
          native.conns.set(conn, ws)
          ws.onmessage = (e) => args.events.onmessage(typeof e.data === 'string' ? new TextEncoder().encode(e.data).buffer : e.data)
          ws.onclose = () => args.events.onmessage({ closed: 'closed' })
          return conn
        }
        case 'collab_send': {
          const bytes = new Uint8Array(args)
          native.conns.get(Number(opts.headers['x-conn']))?.send(bytes[0] === 1 ? bytes : new TextDecoder().decode(bytes))
          return null
        }
        case 'collab_close':
          native.conns.get(args.conn)?.close()
          return null
        case 'write_file': {
          const path = decodeURIComponent(opts.headers['x-path'])
          if (window.__fake.failWrite) throw window.__fake.failWrite
          const bytes = new Uint8Array(args)
          let text = ''
          for (let i = 0; i < bytes.length; i += 32768) text += String.fromCharCode(...bytes.subarray(i, i + 32768))
          // For a test that stops the page in the middle of a save, before the file is replaced or after.
          if (native.hang === 'before') await new Promise(() => {})
          await window.__write(path, btoa(text))
          if (native.hang === 'after') await new Promise(() => {})
          window.__fake.writes.push({ path, size: bytes.length, at: Date.now() })
          return null
        }
      }
      return real(cmd, args, opts)
    }
  })
  await context.exposeBinding('__relayUrl', () => relay().url)
}

/** Runs in the page before the app: a stand-in for window.__TAURI_INTERNALS__. */
function fakeTauri() {
  let cb = 0
  const fake = {
    files: new Map(),
    writes: [],
    opened: [],
    calls: [],
    listeners: {},
    failWrite: null,
    failRead: null,
    writeDelay: 0,
    clock: Date.now(),
    savePath: null,
    /** What each save dialog suggested: a name, or a path when it starts in a folder. */
    saveDialogs: [],
    destroyed: false,
    infoOverride: new Map(),
    /** Symbolic links: each path to the path it leads to. Reading, writing and looking at one goes to its target, as on disk. */
    links: new Map(),
    emit(event, payload) {
      for (const id of fake.listeners[event] ?? []) window[`_${id}`]?.({ event, id: 0, payload })
    },
  }
  window.__fake = fake
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} }
  const fsUrl = (path, info = false) => `/__fs?path=${encodeURIComponent(path)}${info ? '&info=1' : ''}`
  fake.fsUrl = fsUrl
  window.__TAURI_INTERNALS__ = {
    metadata: { currentWindow: { label: 'main' }, currentWebview: { windowLabel: 'main', label: 'main' } },
    plugins: {},
    transformCallback: (fn) => {
      const id = ++cb
      window[`_${id}`] = fn
      return id
    },
    unregisterCallback: () => {},
    convertFileSrc: (p) => p,
    invoke: async (cmd, args, opts) => {
      fake.calls.push(cmd)
      const real = (path) => fake.links.get(path) ?? path
      if (args?.path) args = { ...args, path: real(args.path) }
      switch (cmd) {
        case 'same_file':
          return real(args.a) === real(args.b) && (fake.files.has(real(args.a)) || (await fetch(fsUrl(real(args.a), true)).then((r) => r.json())).exists)
        case 'read_file': {
          if (fake.failRead) throw fake.failRead
          if (fake.files.has(args.path)) return fake.files.get(args.path).buffer.slice(0)
          const res = await fetch(fsUrl(args.path))
          if (!res.ok) throw `No such file or directory (os error 2): ${args.path}`
          return await res.arrayBuffer()
        }
        case 'path_info': {
          if (fake.infoOverride.has(args.path)) return fake.infoOverride.get(args.path)
          if (fake.files.has(args.path)) return { exists: true, isDir: false, size: fake.files.get(args.path).length, modifiedMs: fake.files.get(args.path).mtime }
          return (await fetch(fsUrl(args.path, true))).json()
        }
        case 'write_file': {
          const path = real(decodeURIComponent(opts.headers['x-path']))
          if (fake.failWrite) throw fake.failWrite
          const bytes = new Uint8Array(args)
          if (fake.writeDelay) await new Promise((r) => setTimeout(r, fake.writeDelay))
          if (opts?.headers?.['x-no-clobber'] && fake.files.has(path)) throw 'Choose a new file name for the OCR copy.'
          bytes.mtime = ++fake.clock
          fake.files.set(path, bytes)
          fake.writes.push({ path, size: bytes.length, at: Date.now() })
          return null
        }
        case 'plugin:opener|open_url':
          fake.opened.push(args.url)
          // The real opener's default scope: http(s), mailto and tel only.
          if (!/^(https?:|mailto:|tel:)/i.test(args.url)) throw `Not allowed to open url ${args.url}`
          return null
        case 'plugin:dialog|save':
          fake.saveDialogs.push(args.options?.defaultPath)
          return fake.savePath
        case 'plugin:dialog|open':
          return fake.picked ?? null
        case 'plugin:event|listen':
          ;(fake.listeners[args.event] ??= []).push(args.handler)
          return args.handler
        case 'plugin:event|unlisten':
          return null
        case 'plugin:window|destroy':
          fake.destroyed = true
          return null
        case 'window_snapshot': {
          const bin = atob(await window.__windowSnapshot())
          const png = new Uint8Array(bin.length)
          for (let i = 0; i < bin.length; i++) png[i] = bin.charCodeAt(i)
          fake.snapshots = (fake.snapshots ?? 0) + 1
          return png.buffer
        }
        case 'take_pending_opens':
        case 'history_list':
          return []
        case 'history_usage':
          return 0
        case 'ocr_list_packs':
          return { installed: [], totalBytes: 0 }
        case 'cloud_folders':
          return []
        case 'release_notes':
        case 'plugin:updater|check':
        case 'check_update':
          throw 'offline'
        default:
          return null
      }
    },
  }
}

export async function open(page, paths) {
  await page.evaluate((p) => window.__workspace.useWorkspace.getState().openPaths(p), Array.isArray(paths) ? paths : [paths])
}

/**
 * Saves a screenshot of `target` (a selector or a locator) to `path`, or of the whole window
 * without one. Crop to the part the picture is about: the whole window at 2x is 2800 pixels wide,
 * and chat apps and models shrink a picture that big, which blurs it again. It throws when the
 * window cuts the part off: launch() it with a viewport big enough to hold it.
 */
export async function shot(page, path, target) {
  const el = typeof target === 'string' ? page.locator(target).first() : target
  if (el) {
    await el.scrollIntoViewIfNeeded()
    const box = await el.boundingBox()
    const view = page.viewportSize()
    if (box && view && (box.x < -0.5 || box.y < -0.5 || box.x + box.width > view.width + 0.5 || box.y + box.height > view.height + 0.5)) {
      throw new Error(`shot(${path}): the ${Math.round(box.width)}×${Math.round(box.height)} target doesn't fit the ${view.width}×${view.height} window. Pass launch() a bigger viewport.`)
    }
  }
  await (el ?? page).screenshot({ path, animations: 'disabled' })
}

export const tabs = (page) =>
  page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.map((t) => ({ id: t.id, kind: t.kind, title: t.title, path: t.path, dirty: t.dirty })))

export const active = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)

/** Visible text of the app's own dialog, or null. */
export const dialogText = (page) => page.evaluate(() => document.querySelector('.dialog, [role=dialog], [role=alertdialog]')?.textContent ?? null)

/** Answers the question for the person's name, which the first click that needs it asks; nothing if they've given one. */
export async function giveName(page, name) {
  const ask = page.getByRole('dialog', { name: 'What’s your name?' })
  if (!(await ask.count())) return
  await ask.getByLabel('Your name').fill(name)
  await ask.getByRole('button', { name: 'Continue' }).click()
}

export async function start(page) {
  await page.goto(BASE)
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
  // Close the welcome tour if it shows.
  await page.waitForTimeout(500)
  await checkPage(page)
}

export async function checkPage(page) {
  check('page identity', page.url() === BASE && /Writan|Workspace/i.test(await page.title()), `${page.url()} | ${await page.title()}`)
  check('app rendered without a framework overlay', await page.locator('.app').count() > 0 && await page.locator('vite-error-overlay').count() === 0)
}

/**
 * What `read` gives once `ok` accepts it, or after five seconds whatever it gives then, for
 * something that takes a moment to reach the other copy. Pass the answer to check().
 */
export async function settled(read, ok) {
  const until = Date.now() + 5000
  for (;;) {
    const value = await read()
    if (ok(value) || Date.now() > until) return value
    await new Promise((resolve) => setTimeout(resolve, 50))
  }
}

/** Reloads the page as after a crash, once the edits so far are in the crash log. */
export async function crash(page) {
  await page.evaluate(() => window.__writeRecovery())
  await page.reload()
}

let failures = 0
export function check(name, ok, detail = '') {
  if (!ok) failures++
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? '  — ' + detail : ''}`)
}
export const done = async (browser, logs) => {
  if (logs?.length) console.log(logs.slice(0, 30).join('\n'))
  check('no unhandled page errors', !logs?.some((l) => l.startsWith('[pageerror]')))
  await browser.close()
  process.exitCode = failures ? 1 : 0
}

/** A PDF: one page with a signature whose byte range fits (its contents are made up), or doesn't. */
export function signedPdf(fits = true, marks = '') {
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /SigFlags 3 >> >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Annots [4 0 R MARKS] >>'.replace('MARKS', marks),
    '<< /Type /Annot /Subtype /Widget /FT /Sig /T (Sig) /V 5 0 R /Rect [0 0 0 0] /P 3 0 R /F 132 >>',
    `<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange [0 1000 2000 3000] /Contents <${'ab'.repeat(40)}> >>`,
  ]
  let out = '%PDF-1.7\n'
  const offsets = objects.map((o, i) => {
    const at = out.length
    out += `${i + 1} 0 obj\n${o}\nendobj\n`
    return at
  })
  const xref = out.length
  out += `xref\n0 6\n0000000000 65535 f \n${offsets.map((v) => `${String(v).padStart(10, '0')} 00000 n \n`).join('')}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`
  const before = out.indexOf('/Contents <') + '/Contents '.length + (fits ? 0 : 3)
  const after = out.indexOf('>', before) + 1
  // The numbers keep their width, so filling them in moves nothing.
  const pad = (n) => String(n).padStart(4, '0')
  return out.replace('1000 2000 3000', `${pad(before)} ${pad(after)} ${pad(out.length - after)}`)
}
