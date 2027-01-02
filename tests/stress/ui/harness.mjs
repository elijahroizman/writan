// Shared setup for the stress scripts: a browser on a VITE_TEST_HOOKS build with a fake Tauri
// bridge, so app-only code (saving, autosave, the close prompt, opening links) runs for real.
//
// Paths the app opens are real paths on this machine: read_file serves them from disk. Writes go
// to an in-memory overlay (window.__fake.files) that later reads see; nothing on disk changes.
// window.__fake.failWrite = 'message' makes every write_file reject with that message.
import { chromium, webkit } from 'playwright'
import { spawn } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { engineId } from '../../../scripts/engine-id.mjs'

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
// SCALE=2 draws as a Retina screen does, for a bug that shows only there.
export async function launch({ scale = Number(process.env.SCALE) || 1, viewport = { width: 1400, height: 900 }, tauri = true, init, initArg, scrollbars = false, timezoneId, locale, defaultBlocks = false } = {}) {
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
    if (field.isContentEditable) {
      const range = getSelection().getRangeAt(0)
      range.deleteContents()
      range.insertNode(document.createTextNode(data))
      range.collapse(false)
    } else field.setRangeText(data, field.selectionStart, field.selectionEnd, 'end')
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
  let id
  const port = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('The relay didn’t start within 15 seconds')), 15_000)
    let out = ''
    child.stdout.on('data', (chunk) => {
      out += chunk
      const listening = /^Relay listening on ws:\/\/[^:]+:(\d+)\//m.exec(out)
      if (!listening) return
      clearTimeout(timer)
      id = /^id (\w+)$/m.exec(out)?.[1]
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
  // The test doesn't wait for an answer from one that's gone. Its page does (`fromPage`), as its Writan stopped with it.
  let gone = false
  child.once('exit', () => {
    gone = true
    for (const answer of waiting.values()) answer({ error: 'The relay stopped.', gone: true })
    waiting.clear()
  })
  child.stdin?.on('error', () => {})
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
      if (gone) return resolve({ error: 'The relay stopped.', gone: true })
      const id = ++commands
      waiting.set(id, resolve)
      child.stdin.write(`${JSON.stringify({ ...args, id, cmd })}\n`)
    })
  const fromPage = async (cmd, args) => {
    const said = await command(cmd, args)
    return said.gone ? new Promise(() => {}) : said
  }
  /** Stops it dead, as when the computer it's on loses power. */
  const kill = () =>
    new Promise((resolve) => {
      child.once('exit', resolve)
      child.kill('SIGKILL')
    })
  /** Stops it from hearing or saying anything until it thaws. Not on Windows. */
  const freeze = () => child.kill('SIGSTOP')
  const thaw = () => child.kill('SIGCONT')
  return { url, port, id, command, fromPage, kill, freeze, thaw, mcp: `http://127.0.0.1:${port}/mcp/agents-test-token`, share: (page) => page.addInitScript((relay) => localStorage.setItem('workspace.collabRelay', relay), url) }
}

/**
 * Makes a page share as the app does, before it loads: with sessions `relay()` keeps on disk and can go
 * on with, so it needs `--files` and `--commands`. The page's files are real ones. `relay` is asked
 * each time, as the test can stop one and start another. Guests are pages without `tauri` that join
 * with the link. The page's `__native.publish` can be set to an error for codes to fail with.
 */
export async function shareAsApp(context, page, relay) {
  await context.exposeBinding('__relay', (_, cmd, args) => relay().fromPage(cmd, args))
  await context.exposeBinding('__write', (_, path, data) => writeFileSync(path, Buffer.from(data, 'base64')))
  await context.exposeBinding('__rename', (_, path, name) => renameSync(path, join(dirname(path), name)))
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
        case 'rename_file':
          if (native.hang === 'before') await new Promise(() => {})
          await window.__rename(args.path, args.name)
          if (native.hang === 'after') await new Promise(() => {})
          return null
      }
      return real(cmd, args, opts)
    }
  })
  await context.exposeBinding('__relayUrl', () => relay().url)
}

/**
 * Makes a page join as the app does, before it loads: with a code, and keeping its copy on disk, in
 * the `--files` of `keep()`, a relay of its own with `--commands` that the test can kill with the
 * page. `invite()` is the link to the host's, whom nobody has to ask, and `refusal(session)` is
 * why they don't let anyone in, if they don't. Shared with me is here in `list`, so it survives the page.
 */
export async function joinAsApp(context, page, { invite, keep, refusal }) {
  const list = []
  const tokens = new Map()
  const session = (url) => JSON.parse(Buffer.from(url.replace('writan-p2p://', ''), 'base64url')).session
  await context.exposeBinding('__guest', async (_, cmd, args) => {
    if (cmd.startsWith('kept_')) return keep().fromPage(cmd, args)
    if (cmd === 'find') {
      const [, id, token] = /\/v1\/([^?]+)\?token=(.*)/.exec(await invite())
      tokens.set(id, token)
      const entry = { addr: { id: 'host', addrs: [] }, session: id, key: 'k', engine: engineId(fileURLToPath(new URL('../../..', import.meta.url))), version: '1.0.0' }
      return { ok: `writan-p2p://${Buffer.from(JSON.stringify(entry)).toString('base64url')}` }
    }
    if (cmd === 'way') {
      const id = session(args.url)
      const why = refusal(id)
      if (why) return { error: why }
      return { ok: { url: (await invite()).replace(/\/v1\/.*/, `/v1/${id}`), token: tokens.get(id) } }
    }
    const at = list.findIndex((d) => d.id === args?.id)
    if (cmd === 'open') return at < 0 ? { error: 'It isn’t in the list any more.' } : { ok: { invite: list[at].invite, seat: list[at].seat } }
    if (cmd === 'forget' && at >= 0) list.splice(at, 1)
    if (cmd === 'keep') {
      const id = `host/${session(args.invite)}`
      list.splice(0, list.length, { ...args, id }, ...list.filter((d) => d.id !== id))
    }
    return { ok: list.map(({ id, title, kind, name }) => ({ id, title, kind, name })) }
  })
  await page.addInitScript(() => {
    const real = window.__TAURI_INTERNALS__.invoke
    const conns = new Map()
    let last = 0
    const ask = async (cmd, args) => {
      const { ok, error } = await window.__guest(cmd, args)
      if (error) throw error
      return ok
    }
    const base64 = (bytes) => {
      let text = ''
      for (let i = 0; i < bytes.length; i += 32768) text += String.fromCharCode(...bytes.subarray(i, i + 32768))
      return btoa(text)
    }
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      switch (cmd) {
        case 'collab_find':
          return ask('find')
        case 'collab_connect_p2p': {
          const { url, token } = await ask('way', args)
          const ws = new WebSocket(url)
          ws.binaryType = 'arraybuffer'
          await new Promise((resolve, reject) => {
            ws.onopen = resolve
            ws.onerror = () => reject({ code: null, message: 'Couldn’t reach the person sharing.' })
          })
          const conn = ++last
          conns.set(conn, ws)
          ws.onmessage = ({ data }) => {
            const text = typeof data === 'string'
            if (args.keep) void window.__guest('kept_hear', { who: args.keep, ...(text ? { text: data } : { binary: base64(new Uint8Array(data)) }) })
            args.events.onmessage(text ? new TextEncoder().encode(data).buffer : data)
          }
          ws.onclose = () => args.events.onmessage({ closed: 'closed' })
          return { conn, token, seat: args.seat ?? 'their seat' }
        }
        case 'collab_send': {
          const bytes = new Uint8Array(args)
          conns.get(Number(opts.headers['x-conn']))?.send(bytes[0] === 1 ? bytes : new TextDecoder().decode(bytes))
          return null
        }
        case 'collab_close':
          conns.get(args.conn)?.close()
          return null
        // Their computer can't have the session, so it pauses. In appsTogether it can.
        case 'collab_ready':
          throw 'no room'
        case 'shared_with_me':
          return ask('list')
        case 'shared_with_me_open':
          return ask('open', args)
        case 'shared_with_me_keep':
          await ask('keep', args)
          return null
        case 'shared_with_me_forget':
          await ask('forget', args)
          return null
        case 'shared_kept_open':
        case 'shared_kept_back': {
          const kept = await ask(cmd.replace('shared_', ''), { ...args, doc: args.id })
          return kept ? Uint8Array.from(atob(kept), (c) => c.charCodeAt(0)).buffer : new ArrayBuffer(0)
        }
        case 'shared_kept_check':
          return ask('kept_check', { days: Number(sessionStorage.getItem('days') ?? 0) })
        case 'shared_kept_unsent':
        case 'shared_kept_has_unsent':
        case 'shared_kept_close':
        case 'shared_kept_longer':
          return ask(cmd.replace('shared_', ''), { ...args, doc: args.id })
      }
      return real(cmd, args, opts)
    }
  })
  return { list }
}

/** How tests type into and read each kind of document, in the page. */
const TYPING = {
  docx: {
    ready: () => !!window.__docxEditor,
    type: (text) => window.__docxEditor.run({ cmd: 'insertText', text: `${text} ` }),
    read: () => document.querySelector('.view[data-active="true"] .docx-pages')?.innerText ?? '',
  },
  // Each text in a row of its own, by its length.
  xlsx: {
    ready: () => !!window.__sheets,
    type: (text) => window.__sheets.run({ cmd: 'input', sheet: 0, row: 40 + text.length, col: 0, text }),
    read: () => Array.from({ length: 40 }, (_, i) => JSON.parse(window.__sheets.doc.cell(0, 40 + i, 0)).display).join(' '),
  },
}

/**
 * Ada shares and Bo joins, both in the app (`shareAsApp`, `joinAsApp`), with files in a folder that
 * goes with the test. Build their relay first: cd src-tauri && cargo build -p collab-relay
 */
export async function appPair(name) {
  const dir = mkdtempSync(join(tmpdir(), `writan-${name}-`))
  process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
  const hostArgs = ['--files', join(dir, 'host'), '--commands']
  const guestArgs = ['--files', join(dir, 'guest'), '--commands']
  let [relay, files] = await Promise.all([startRelay(hostArgs), startRelay(guestArgs)])
  const [a, b] = await Promise.all([launch(), launch()])
  let link = ''
  let kind = TYPING.docx
  let differs = false
  const refusal = (session) => {
    if (!existsSync(join(dir, 'host', `host-${session}`))) return { code: 'no-session', message: 'The person sharing stopped sharing this document.' }
    return differs ? { code: 'version', message: 'You and the person sharing have different versions of Writan, which can’t edit together.' } : null
  }
  await shareAsApp(a.context, a.page, () => relay)
  const { list } = await joinAsApp(b.context, b.page, { invite: () => link, keep: () => files, refusal })
  await Promise.all([start(a.page), start(b.page)])

  const share = (page) => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
  const starts = (page) => page.waitForFunction(() => window.__workspace)
  const isLive = (s) => s?.status === 'live' && !s.message
  const live = async (page) => isLive(await settled(() => share(page), isLive))
  const banner = (page) => page.locator('.collab-banner').innerText({ timeout: 1000 }).catch(() => '')
  const says = async (page, words) => (await settled(() => banner(page), (t) => t.includes(words))).includes(words)
  const text = (page) => page.evaluate(kind.read)
  const type = (page, words) => page.evaluate(kind.type, words)
  const has = async (page, words) => (await settled(() => text(page), (t) => t.includes(words))).includes(words)
  const close = (page) => page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab())
  /** Its name is asked only once. */
  const named = (page, who) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1000 }).then(() => giveName(page, who), () => {})
  const ready = (page) => page.waitForFunction(kind.ready)
  const hostOpens = async (file) => {
    await open(a.page, file)
    await ready(a.page)
    return live(a.page)
  }
  return {
    a, b, list, share, live, says, banner, text, type, has, close, ready, hostOpens,
    /** Opens a sample at the host's as a file of its own, shares it, and has Bo join. The file's path. */
    async begin(ext, title = 'Plan') {
      kind = TYPING[ext]
      const file = join(dir, `${title}.${ext}`)
      copyFileSync(fileURLToPath(new URL(`../samples/L1-layout-check.${ext}`, import.meta.url)), file)
      await open(a.page, file)
      await ready(a.page)
      await a.page.getByRole('button', { name: 'Share', exact: true }).click()
      await named(a.page, 'Ada')
      await live(a.page)
      await a.page.keyboard.press('Escape')
      link = (await share(a.page)).invite
      await b.page.getByRole('tab', { name: 'Home' }).click()
      await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
      const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
      await dialog.getByLabel('Code').fill('123456')
      await dialog.getByRole('button', { name: 'Join' }).click()
      await named(b.page, 'Bo')
      await ready(b.page)
      check(`${ext}: a guest joins with the code`, (await live(b.page)) && (await live(a.page)))
      return file
    },
    async hostCloses() {
      await a.page.evaluate(() => window.__workspace.useWorkspace.getState().save())
      await close(a.page)
      await says(b.page, 'closed the document')
    },
    /** Bo's Writan stops dead, if it hasn't quit, and starts again. */
    async again() {
      await files.kill()
      const went = b.page.reload()
      files = await startRelay(guestArgs)
      await went
      await starts(b.page)
    },
    /** The file of the session at Ada's. */
    hostLog: () => join(dir, 'host', readdirSync(join(dir, 'host')).find((n) => n.startsWith('host-')), 'log'),
    /** Ada's Writan stops dead, and starts again. With `between`, that's what happens to her computer's files meanwhile, and
     * her page's crash recovery has nothing. */
    async hostCrashes(between) {
      if (!between) await a.page.evaluate(() => window.__writeRecovery())
      await relay.kill()
      await between?.()
      const went = a.page.reload()
      relay = await startRelay(hostArgs, { port: relay.port })
      await went
      await starts(a.page)
      await ready(a.page)
    },
    /** Whether Ada's Writan is another version than Bo's. */
    differ: (now) => (differs = now),
    /** What anyone sends Ada gets no further than the connection. */
    freeze: () => relay.freeze(),
    thaw: () => relay.thaw(),
    /** Both have it, and only once. */
    async once(words) {
      const there = (await has(a.page, words)) && (await has(b.page, words))
      return there && [await text(a.page), await text(b.page)].every((t) => t.split(words).length === 2)
    },
    async same() {
      const theirs = await text(b.page)
      return (await settled(() => text(a.page), (t) => t === theirs)) === theirs
    },
    /** The copies on Bo's disk. */
    kept: () => readdirSync(join(dir, 'guest', 'guests')).filter((n) => n.startsWith('host-')),
    /** Whether Bo's disk has changes to the first document in the list that Ada hasn't got. */
    unsent: async () => (await files.command('kept_has_unsent', { doc: list[0].id })).ok,
    dialog: (title) => b.page.locator('.dialog').filter({ hasText: title }),
    pic: (name) => (process.env.SHOTS ? shot(b.page, join(process.env.SHOTS, `guest-${name}.png`)) : undefined),
    async end() {
      a.logs.push(...b.logs)
      await b.browser.close()
      await done(a.browser, a.logs.filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
    },
  }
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
        case 'rename_file': {
          const to = args.path.replace(/[^/]*$/, () => args.name)
          if (fake.renameDelay) await new Promise((r) => setTimeout(r, fake.renameDelay))
          if (fake.files.has(to)) throw `There's already a file called “${args.name}” there.`
          if (!fake.files.has(args.path)) throw `“${args.path}” isn't there anymore.`
          fake.files.set(to, fake.files.get(args.path))
          fake.files.delete(args.path)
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
 * without one. Crop to the part the picture is about. It throws when the window cuts the part off:
 * launch() it with a viewport big enough to hold it.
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

/** Goes to one of the inspector's tabs, Edit or Document, when Labs has them on. */
export const inspectorTab = (page, name) => page.locator('.view[data-active=true] .pane.right').getByRole('tab', { name, exact: true }).click()

export const active = (page) => page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)

/** Visible text of the app's own dialog, or null. */
export const dialogText = (page) => page.evaluate(() => document.querySelector('.dialog, [role=dialog], [role=alertdialog]')?.textContent ?? null)

/** Answers the question for the person's name, which the first click that needs it asks; nothing if they've given one. */
export async function giveName(page, name) {
  const ask = page.getByRole('dialog', { name: 'What’s your name?' })
  // Sharing asks a moment after its panel opens, and only the first time.
  await ask.waitFor({ timeout: 1500 }).catch(() => {})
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
export async function settled(read, ok, within = 5000) {
  const until = Date.now() + within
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

/**
 * People who can each share, join, and have a session for someone else, as in the app: every page has a relay of
 * its own (`--files`, `--commands`) that keeps its files and can be killed with it. Nobody is asked to let anyone
 * in. `share(i)` gives the link the others join with. Build the relay first: cd src-tauri && cargo build -p collab-relay
 */
export async function appsTogether(name, count) {
  const dir = mkdtempSync(join(tmpdir(), `writan-${name}-`))
  process.once('exit', () => rmSync(dir, { recursive: true, force: true }))
  const args = (i) => ['--files', join(dir, `app-${i}`), '--commands']
  const relays = await Promise.all(Array.from({ length: count }, (_, i) => startRelay(args(i))))
  const pages = await Promise.all(Array.from({ length: count }, () => launch()))
  const engine = engineId(fileURLToPath(new URL('../../..', import.meta.url)))
  const inviteTo = (i, session) => `writan-p2p://${Buffer.from(JSON.stringify({ addr: { id: relays[i].id, addrs: [] }, session, key: '', engine, version: '1.0.0' })).toString('base64url')}`
  const entryOf = (url) => JSON.parse(Buffer.from(url.replace('writan-p2p://', ''), 'base64url'))
  const appAt = (url) => relays.findIndex((relay) => relay.id === entryOf(url).addr.id)
  /** Whose computer nobody can reach now, and which network each is on: only those on the same one reach each other. */
  const away = new Set()
  const nets = relays.map(() => 0)
  const reaches = (from, to) => to >= 0 && !away.has(from) && !away.has(to) && nets[from] === nets[to]
  /** How far the clock of `lost.rs` is ahead, so that a test needn't wait for a minute. */
  let ahead = 0
  const now = () => Date.now() + ahead
  /** Someone's Writan heard where a session is. */
  const heard = (i, session) => pages[i].page.evaluate((s) => window.__news?.(s), session).catch(() => {})
  /** What the app does in the background (`run_errands` in mod.rs), more often. */
  const errands = async () => {
    for (const [i, relay] of relays.entries()) {
      if (away.has(i)) continue
      const { ok: all = [] } = await relay.command('turn_errands')
      for (const errand of all) {
        const to = appAt(errand.to)
        if (!reaches(i, to)) continue
        const place = appAt(errand.place.to) === i ? { ...errand.place, to: inviteTo(i, errand.session) } : errand.place
        const { ok } = await relays[to].command('turn_tell', { ...errand, place, from: relay.id })
        if (ok?.news) await heard(to, errand.session)
        await relay.command('turn_told', { errand, known: ok.known, later: ok.later })
        if (ok.later) await heard(i, errand.session)
      }
    }
  }
  /** What it does about a session whose holder is lost (`run` in going_on.rs). */
  let rounds = 0
  const going = async () => {
    rounds++
    for (const [i, relay] of relays.entries()) {
      if (away.has(i)) continue
      const { ok: asks = [] } = await relay.command('lost_asks', { now: now(), random: Math.floor(Math.random() * 2 ** 32) })
      for (const { ask, me, others } of asks) {
        for (const [who, invite] of others) {
          const to = appAt(invite)
          if (!reaches(i, to)) continue
          const { ok: answer } = await relays[to].command('lost_asked', { ask, from: me, now: now() })
          const { ok: news } = await relay.command('lost_answered', { ask, who, answer, now: now() })
          if (news) await heard(i, ask.session)
        }
      }
      const { ok: goes = [] } = await relay.command('lost_goes', { now: now() })
      for (const { session, copy, own } of goes) {
        const at = lists[i].find((d) => d.id === copy)
        const { error } = await relay.command('lost_go', { session, now: now(), home: own ? null : { invite: at.invite, seat: at.seat } })
        if (error) console.log(`app ${i} couldn’t go on: ${error}`)
        else await heard(i, session)
      }
    }
  }
  /** One after another, as each waits for the one before. */
  const often = (job) => {
    const run = () => void job().catch(() => {}).then(() => setTimeout(run, 500).unref())
    run()
  }
  const lists = relays.map(() => [])
  /** Who can't have a session that's offered to them, as when they aren't online. */
  const cannot = new Set()
  /** How many count, as each heard it since they connected last. */
  const counts = relays.map(() => 0)
  often(errands)
  often(going)
  let shared = null
  let seats = 0
  await Promise.all(
    pages.map(async ({ context, page }, i) => {
      const list = lists[i]
      await shareAsApp(context, page, () => relays[i])
      await context.exposeBinding('__person', async (_, cmd, a) => {
        const own = (command, rest) => relays[i].fromPage(command, rest)
        if (cmd === 'find') return { ok: inviteTo(shared.by, shared.session) }
        if (cmd === 'way') {
          const { session } = entryOf(a.url)
          const at = appAt(a.url)
          if (!reaches(i, at)) return { error: { code: null, message: 'Couldn’t reach the person sharing.' } }
          const { ok } = await relays[at].command('way', { session, seat: a.seat ?? '', at: a.at, canHost: a.canHost })
          if (ok.news) await heard(at, session)
          if (ok.token) return { ok: { url: `ws://127.0.0.1:${relays[at].port}/v1/${session}`, token: ok.token, seat: a.seat || `seat-${++seats}` } }
          return { error: ok.at ? { code: 'moved', message: 'moved', at: ok.at } : { code: ok.code, message: ok.code } }
        }
        if (cmd === 'turn_ready' && cannot.has(i)) return { error: 'Couldn’t reach the internet relays.' }
        if (cmd === 'turn_ready') {
          const { error } = await own(cmd, a)
          return error ? { error } : { ok: inviteTo(i, JSON.parse(a.offer).session) }
        }
        if (cmd === 'reached') {
          const session = a.id.split('/')[1]
          return own('turn_reached', { session, client: a.client, to: inviteTo(i, session) })
        }
        if (cmd === 'lost_connected') counts[i] = 0
        if (cmd === 'lost_hears') counts[i] = JSON.parse(a.text).roster?.who.length ?? 0
        if (cmd.startsWith('lost_')) return own(cmd, { ...a, now: now() })
        if (cmd.startsWith('turn_') || cmd.startsWith('kept_')) return own(cmd, a)
        const at = list.findIndex((d) => d.id === a?.id)
        if (cmd === 'keep') {
          const { addr, session } = entryOf(a.invite)
          const id = `${addr.id}/${session}`
          const before = list.find((d) => d.id === id)
          list.splice(0, list.length, { ...a, id, meanwhile: before?.meanwhile }, ...list.filter((d) => d.id !== id))
        }
        if (cmd === 'forget' && at >= 0) list.splice(at, 1)
        if (cmd === 'moved' && at >= 0) list[at].meanwhile = a.at ?? undefined
        if (cmd === 'open') return at < 0 ? { error: 'It isn’t in the list any more.' } : { ok: { invite: list[at].invite, seat: list[at].seat, meanwhile: list[at].meanwhile } }
        return { ok: list.map(({ id, title, kind, name }) => ({ id, title, kind, name })) }
      })
      await page.addInitScript(() => {
        const real = window.__TAURI_INTERNALS__.invoke
        const conns = new Map()
        let last = 1000
        const ask = async (cmd, args) => {
          const { ok, error } = await window.__person(cmd, args)
          if (error) throw error
          return ok
        }
        const base64 = (bytes) => {
          let text = ''
          for (let i = 0; i < bytes.length; i += 32768) text += String.fromCharCode(...bytes.subarray(i, i + 32768))
          return btoa(text)
        }
        // Those that can't be reached any more, by their port.
        window.__cut = (ports) => conns.forEach(({ ws }) => ports.includes(Number(new URL(ws.url).port)) && ws.close())
        window.__cuts = () => [...conns.values()].some(({ ws }) => ws.readyState === WebSocket.CLOSING)
        const open = async (url, seat, { keep, events }, session) => {
          const ws = new WebSocket(url)
          ws.binaryType = 'arraybuffer'
          await new Promise((resolve, reject) => {
            ws.onopen = resolve
            ws.onerror = () => reject({ code: null, message: 'Couldn’t reach the person sharing.' })
          })
          const conn = ++last
          conns.set(conn, { ws, seat })
          ws.onmessage = ({ data }) => {
            const text = typeof data === 'string'
            if (keep) void window.__person('kept_hear', { who: keep, ...(text ? { text: data } : { binary: base64(new Uint8Array(data)) }) })
            if (session && text && data.startsWith('{"t":"next",')) void window.__person('lost_hears', { session, text: data })
            events.onmessage(text ? new TextEncoder().encode(data).buffer : data)
          }
          ws.onclose = () => {
            conns.delete(conn)
            const another = [...conns.values()].some((c) => c.session === session)
            if (session && !another) window.__said = window.__person('lost_connected', { session, there: false })
            events.onmessage({ closed: 'closed' })
          }
          conns.get(conn).session = session
          if (session) await window.__person('lost_connected', { session, there: true })
          return conn
        }
        // It can get a code there again.
        const here = (held) => {
          if (held) window.__native.sessions.set(held.session, { url: held.localUrl, token: held.token })
          return held
        }
        const listeners = []
        window.__news = (session) => listeners.forEach((f) => f({ event: 'collab-heard', id: 0, payload: session }))
        window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
          const conn = conns.get(Number(opts?.headers?.['x-conn'] ?? args?.conn))
          switch (cmd) {
            case 'collab_find':
              return ask('find')
            case 'collab_connect_p2p': {
              const doc = args.agent ? undefined : args.keep?.id
              const latest = doc && (await ask('lost_watch', { doc }))
              const at = latest && latest.turn > (args.at?.turn ?? 0) ? latest : args.at
              const { url, token, seat } = await ask('way', { url: args.url, seat: args.seat, at, canHost: !!doc })
              return { conn: await open(url, seat, args, doc?.split('/')[1]), token, seat }
            }
            case 'collab_reached':
              return ask('reached', args)
            case 'collab_connect':
              if (args.keep) return open(args.url, null, args)
              break
            case 'collab_send': {
              if (!conn) break
              const bytes = new Uint8Array(args)
              let text = bytes[0] === 1 ? null : new TextDecoder().decode(bytes)
              // The relay hears from p2p.rs who someone was let in as.
              if (conn.seat && text?.startsWith('{"t":"hello"')) text = JSON.stringify({ ...JSON.parse(text), seat: conn.seat })
              conn.ws.send(text ?? bytes)
              return null
            }
            case 'collab_close':
              if (!conn) break
              conn.ws.close()
              return null
            case 'plugin:event|listen':
              if (args.event === 'collab-heard') listeners.push(window[`_${args.handler}`])
              break
            case 'collab_ready':
              return ask('turn_ready', { ...args, doc: args.id })
            case 'collab_known': {
              const now = await ask('turn_known', args)
              if (now?.here) here(now.here)
              if (args.own && now?.there) await ask('lost_watch', { doc: `own/${args.session}` })
              return now
            }
            case 'collab_forget':
            case 'collab_follow':
              return ask(cmd.replace('collab_', 'turn_'), args)
            case 'collab_held':
              return here(await ask('turn_held', { doc: args.id }))
            case 'shared_with_me':
              return ask('list')
            case 'shared_with_me_open':
            case 'shared_with_me_keep':
            case 'shared_with_me_forget':
            case 'shared_with_me_moved':
              return ask(cmd.replace('shared_with_me_', ''), args)
            case 'shared_kept_open':
            case 'shared_kept_back': {
              const kept = await ask(cmd.replace('shared_', ''), { ...args, doc: args.id })
              return kept ? Uint8Array.from(atob(kept), (c) => c.charCodeAt(0)).buffer : new ArrayBuffer(0)
            }
            case 'shared_kept_check':
              return ask('kept_check', { days: 0 })
            case 'shared_kept_left':
              return ask('turn_left', args)
            case 'shared_kept_close':
              await ask('lost_forget', { doc: args.id })
              return ask('kept_close', { ...args, doc: args.id })
            case 'shared_kept_unsent':
            case 'shared_kept_has_unsent':
            case 'shared_kept_longer':
              return ask(cmd.replace('shared_', ''), { ...args, doc: args.id })
          }
          return real(cmd, args, opts)
        }
      })
    }),
  )
  await Promise.all(pages.map(({ page }) => start(page)))
  const people = pages.map(({ page, logs, browser }, i) => {
    const share = () => page.evaluate(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId] ?? null)
    const isLive = (s) => s?.status === 'live' && !s.message
    const text = () => page.evaluate(TYPING.docx.read)
    return {
      page,
      logs,
      browser,
      share,
      text,
      live: async () => isLive(await settled(share, isLive)),
      type: (words) => page.evaluate(TYPING.docx.type, words),
      has: async (words) => (await settled(text, (t) => t.includes(words))).includes(words),
      banner: () => page.locator('.collab-banner').innerText({ timeout: 500 }).catch(() => ''),
      close: () => page.evaluate(() => void window.__workspace.useWorkspace.getState().closeTab()),
      named: (who) => page.getByRole('dialog', { name: 'What’s your name?' }).waitFor({ timeout: 1000 }).then(() => giveName(page, who), () => {}),
      ready: () => page.waitForFunction(TYPING.docx.ready),
      command: (cmd, a) => relays[i].command(cmd, a),
      /** Stops this person's Writan dead, and starts it again. Between `stop` and `start` nobody can reach it. */
      restart: async () => {
        await people[i].stop()
        await people[i].start()
      },
      stop: async () => {
        // With what was open, for crash recovery, and once its files have everything.
        const isKept = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.every((t) => window.__workspace.collabHooks.session(t.id)?.all !== false))
        await settled(isKept, Boolean)
        await page.evaluate(() => window.__writeRecovery())
        const isForgotten = () =>
          page.evaluate(async () => {
            const db = await new Promise((ok) => (indexedDB.open('writan-recovery').onsuccess = (e) => ok(e.target.result)))
            const ids = db.objectStoreNames.contains('docs') ? await new Promise((ok) => (db.transaction('docs').objectStore('docs').getAllKeys().onsuccess = (e) => ok(e.target.result))) : []
            db.close()
            return ids.every((id) => window.__workspace.useWorkspace.getState().tabs.some((t) => t.id === id))
          })
        await settled(isForgotten, Boolean)
        away.add(i)
        await relays[i].kill()
        // Something of the same origin that isn't Writan.
        await page.goto(new URL('licenses.json', BASE).href)
      },
      start: async () => {
        relays[i] = await startRelay(args(i), { port: relays[i].port })
        await page.goto(BASE)
        await page.waitForFunction(() => window.__workspace)
        away.delete(i)
      },
      join: async (who) => {
        await page.getByRole('button', { name: 'Join a shared document…' }).click()
        const dialog = page.getByRole('dialog', { name: 'Join a shared document' })
        await dialog.getByLabel('Code').fill('123456')
        await dialog.getByRole('button', { name: 'Join' }).click()
        await people[i].named(who)
        await people[i].ready()
        return people[i].live()
      },
      shareIt: async (who) => {
        await page.getByRole('button', { name: 'Share', exact: true }).click()
        await people[i].named(who)
        const ok = await people[i].live()
        await page.keyboard.press('Escape')
        const { invite } = await share()
        shared = { by: i, session: /\/v1\/([^?]+)/.exec(invite)[1] }
        return ok
      },
    }
  })
  /** Puts them on networks that don't reach each other, such as `[[0], [1, 2]]`, or all on one with nothing. */
  const split = async (groups = [relays.map((_, i) => i)]) => {
    groups.forEach((group, net) => group.forEach((i) => (nets[i] = net)))
    await Promise.all(pages.map(({ page }, i) => page.evaluate((ports) => window.__cut?.(ports), relays.filter((_, to) => to !== i && !reaches(i, to)).map((r) => r.port))))
    // Each of them has to know it before time passes.
    await Promise.all(pages.map(({ page }) => page.waitForFunction(() => !window.__cuts?.()).then(() => page.evaluate(() => window.__said))))
  }
  /** Time passes for whoever lost the holder of a session, once each of them has seen that. */
  const later = async (seconds) => {
    const now = rounds
    await settled(() => rounds, (n) => n > now + 1, 20_000)
    ahead += seconds * 1000
  }
  return { dir, people, away, cannot, counts, split, later, session: () => shared.session }
}

