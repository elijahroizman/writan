import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { availableParallelism, tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'
import { resultsFor } from './browser-results.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const host = '127.0.0.1'
const port = Number(process.env.WRITAN_PORT) || 4173
const url = `http://${host}:${port}/`
const timeout = 180_000
// Persistent Chromium pool (one supervised Chromium per worker slot, fresh BrowserContext and
// isolated Node process per test). BROWSER_TEST_JOBS=1 runs them in turn with live output.
const jobs = Math.max(1, Number(process.env.BROWSER_TEST_JOBS) || Math.min(6, Math.max(2, Math.ceil(availableParallelism() * 1.5))))
// Each with the seconds it takes in CI, longest first, so slow tests never start last and hold up
// the tail. `--shard=2/3` runs the second of three parts that take about as long: CI splits them
// over jobs. The seconds only have to be roughly right.
const all = [
  ['tests/stress/ui/server-unsaved-races.mjs', 64],
  ['tests/stress/ui/server-unsaved-kinds.mjs', 52],
  ['tests/stress/ui/server-unsaved.mjs', 46],
  ['tests/stress/ui/pdf-recovery-wal.mjs', 38],
  ['tests/stress/ui/recovery-open-cell.mjs', 35],
  ['tests/stress/ui/pdf-turned-notes.mjs', 32],
  ['tests/stress/ui/save-conflicts.mjs', 29],
  ['tests/stress/ui/security.mjs', 29],
  ['tests/stress/ui/recovery-oplog.mjs', 27],
  ['tests/stress/ui/pdf-other-letters.mjs', 24],
  ['tests/stress/ui/quit-failed.mjs', 23],
  ['tests/stress/ui/offline-ocr.mjs', 22],
  ['tests/stress/ui/pdf-nap.mjs', 15],
  ['tests/stress/ui/nasty.mjs', 14],
  ['tests/stress/ui/collab-guest-quit.mjs', 13],
  ['tests/stress/ui/pdf-comments-kept.mjs', 12],
  ['tests/stress/ui/auto-title.mjs', 30],
  ['tests/stress/ui/agents-kept-out.mjs', 15],
  ['tests/stress/ui/home-previews.mjs', 10],
  ['tests/stress/ui/analytics.mjs', 10],
  ['tests/stress/ui/markdown-read-only.mjs', 9],
  ['tests/stress/ui/update-restart.mjs', 9],
  ['tests/stress/native/save-conflict.mjs', 9],
  ['tests/stress/ui/session.mjs', 9],
  ['tests/stress/ui/word-on-demand.mjs', 9],
  ['tests/stress/ui/servers.mjs', 9],
  ['tests/stress/ui/slides-animations.mjs', 8],
  ['tests/stress/native/pdf-flatten.mjs', 8],
  ['tests/stress/ui/pdf-new-comments.mjs', 8],
  ['tests/stress/ui/pdf-vector-export.mjs', 7],
  ['tests/stress/ui/pdf-comments-fields.mjs', 7],
  ['tests/stress/ui/pdf-signed.mjs', 7],
  ['tests/stress/ui/pdf-comments.mjs', 7],
  ['tests/stress/ui/word-comments.mjs', 7],
  ['tests/stress/ui/remote-files.mjs', 7],
  ['tests/stress/ui/render-report.mjs', 7],
  ['tests/stress/ui/bundle-loading.mjs', 6],
  ['tests/stress/ui/person-name.mjs', 6],
  ['tests/stress/ui/system-menus.mjs', 6],
  ['tests/stress/ui/folder-sidebar.mjs', 5],
  ['tests/stress/ui/home-recent.mjs', 5],
  ['tests/stress/ui/rename.mjs', 5],
  ['tests/stress/ui/pdf-duplicate-form.mjs', 5],
  ['tests/stress/ui/markdown-paste-picture.mjs', 5],
  ['tests/stress/ui/datasafety.mjs', 5],
  ['tests/stress/ui/save-dialogs.mjs', 5],
  ['tests/stress/ui/pdf-missing-fonts.mjs', 5],
  ['tests/stress/ui/shared-with-me.mjs', 5],
  ['tests/stress/ui/omarchy-theme.mjs', 5],
  ['tests/stress/ui/ux-regressions.mjs', 5],
  ['tests/stress/ui/tabbed-sidebars.mjs', 6],
  ['tests/stress/ui/linked-excel.mjs', 5],
  ['tests/stress/ui/linked-excel-changes.mjs', 6],
  ['tests/stress/ui/linked-excel-undo.mjs', 3],
  ['tests/stress/ui/editor-focus.mjs', 4],
  ['tests/stress/ui/latex-preview.mjs', 4],
  ['tests/stress/ui/latex-switch.mjs', 4],
  ['tests/stress/ui/word-writing.mjs', 4],
  ['tests/stress/ui/onboarding.mjs', 4],
  ['tests/stress/ui/track-changes-recording.mjs', 4],
  ['tests/stress/ui/word-drawings.mjs', 4],
  ['tests/stress/ui/format-painter.mjs', 4],
  ['tests/stress/ui/alt-text.mjs', 3],
  ['tests/stress/ui/pdf-photo-pages.mjs', 4],
  ['tests/stress/ui/edit-picture.mjs', 4],
  ['tests/stress/ui/pdf-comments-odd.mjs', 4],
  ['tests/stress/ui/office-file-types.mjs', 4],
  ['tests/stress/ui/slides-keyboard.mjs', 4],
  ['tests/stress/ui/caret-blink.mjs', 10],
  ['tests/stress/ui/latex-math.mjs', 4],
  ['tests/stress/native/pdf-insert-files.mjs', 4],
  ['tests/stress/ui/pdf-layers.mjs', 4],
  ['tests/stress/ui/pdf-xfa.mjs', 4],
  ['tests/stress/ui/layout-check.mjs', 3],
  ['tests/stress/ui/version-history.mjs', 3],
  ['tests/stress/ui/pdf-selection.mjs', 3],
  ['tests/stress/ui/pdf-turned-fields.mjs', 3],
  ['tests/stress/ui/image-set.mjs', 3],
  ['tests/stress/ui/sheets-freeze.mjs', 3],
  ['tests/stress/ui/pdf-notes-files-layers.mjs', 3],
  ['tests/stress/ui/join-version.mjs', 3],
  ['tests/stress/ui/join-waiting.mjs', 3],
  ['tests/stress/ui/frontend.mjs', 3],
  ['tests/stress/ui/office-paste-picture.mjs', 3],
  ['tests/stress/ui/drop-pictures.mjs', 6],
  ['tests/stress/ui/sheets-comments.mjs', 3],
  ['tests/stress/ui/sheets-links.mjs', 3],
  ['tests/stress/ui/sheets-notes.mjs', 4],
  ['tests/stress/ui/sheets-sort-filter.mjs', 3],
  ['tests/stress/ui/sheets-pivot.mjs', 5],
  ['tests/stress/ui/sheets-slicers.mjs', 5],
  ['tests/stress/ui/sheets-charts.mjs', 6],
  ['tests/stress/ui/sheets-sparklines.mjs', 4],
  ['tests/stress/ui/sheets-pictures.mjs', 5],
  ['tests/stress/ui/sheets-new-shapes.mjs', 5],
  ['tests/stress/ui/sheets-find.mjs', 3],
  ['tests/stress/ui/sheets-print.mjs', 3],
  ['tests/stress/ui/sheets-page-setup.mjs', 3],
  ['tests/stress/ui/sheets-print-options.mjs', 3],
  ['tests/stress/ui/sheets-headers.mjs', 3],
  ['tests/stress/ui/sheets-hide.mjs', 2],
  ['tests/stress/ui/sheets-merge.mjs', 2],
  ['tests/stress/ui/sheets-group.mjs', 2],
  ['tests/stress/ui/image-formats.mjs', 3],
  ['tests/stress/ui/image-marks.mjs', 3],
  ['tests/stress/ui/image-move-marks.mjs', 3],
  ['tests/stress/ui/css-fonts.mjs', 3],
  ['tests/stress/ui/slides-theme-content.mjs', 3],
  ['tests/stress/ui/sheets-rtl.mjs', 3],
  ['tests/stress/ui/sheets-cell-looks.mjs', 3],
  ['tests/stress/ui/sheets-letters.mjs', 3],
  ['tests/stress/ui/sheets-protection.mjs', 4],
  ['tests/stress/ui/sheets-names.mjs', 4],
  ['tests/stress/ui/sheets-table-looks.mjs', 5],
  ['tests/stress/ui/sheets-growing-tables.mjs', 2],
  ['tests/stress/ui/pdf-jpx-small.mjs', 3],
  ['tests/stress/ui/themes.mjs', 2],
  ['tests/stress/ui/title-bar-menus.mjs', 2],
  ['tests/stress/ui/scrollbars.mjs', 5],
  ['tests/stress/ui/slides-presenter.mjs', 2],
  ['tests/stress/ui/part-history.mjs', 2],
  ['tests/stress/ui/markdown-preview.mjs', 2],
  ['tests/stress/ui/office-password.mjs', 9],
  ['tests/stress/ui/sheets-basics.mjs', 2],
  ['tests/stress/ui/pdf-to-word.mjs', 2],
  ['tests/stress/ui/slides-text.mjs', 2],
  ['tests/stress/ui/slides-find.mjs', 2],
  ['tests/stress/ui/slides-word-links.mjs', 2],
  ['tests/stress/ui/pdf-form-save.mjs', 2],
  ['tests/stress/ui/excel-visuals.mjs', 2],
  ['tests/stress/ui/slides-video.mjs', 2],
  ['tests/stress/ui/slides-media.mjs', 8],
  ['tests/stress/ui/sheets-autofill.mjs', 2],
  ['tests/stress/ui/slides-objects.mjs', 2],
  ['tests/stress/ui/slides-shapes.mjs', 3],
  ['tests/stress/ui/slides-connectors.mjs', 3],
  ['tests/stress/ui/slides-table-cells.mjs', 3],
  ['tests/stress/ui/slides-fills.mjs', 3],
  ['tests/stress/ui/slides-size-footers.mjs', 3],
  ['tests/stress/ui/slides-sections.mjs', 3],
  ['tests/stress/ui/slides-layouts.mjs', 3],
  ['tests/stress/ui/slides-comments.mjs', 4],
  ['tests/stress/ui/slides-charts.mjs', 4],
  ['tests/stress/ui/slides-animating.mjs', 12],
  ['tests/stress/ui/slides-animation-parts.mjs', 12],
  ['tests/stress/ui/pdf-damaged.mjs', 2],
  ['tests/stress/ui/csv-encoding.mjs', 2],
  ['tests/stress/ui/tracked-changes.mjs', 2],
  ['tests/stress/ui/slides-clipboard.mjs', 2],
  ['tests/stress/ui/slides-formatted-text.mjs', 5],
  ['tests/stress/ui/slides-copy-slides.mjs', 5],
  ['tests/stress/ui/new-presentation.mjs', 2],
  ['tests/stress/ui/sheets-kept-results.mjs', 2],
  ['tests/stress/ui/sheets-viewport.mjs', 2],
  ['tests/stress/ui/legacy-ppt.mjs', 2],
  ['tests/stress/ui/old-formats.mjs', 3],
  ['tests/stress/native/pdf-page-select.mjs', 2],
  ['tests/stress/ui/pdf-close-focused-field.mjs', 2],
  ['tests/stress/ui/reload.mjs', 2],
  ['tests/stress/ui/word-styles.mjs', 2],
  ['tests/stress/ui/word-references.mjs', 3],
  ['tests/stress/ui/word-index.mjs', 3],
  ['tests/stress/ui/word-shapes.mjs', 4],
  ['tests/stress/ui/word-edit-everywhere.mjs', 4],
  ['tests/stress/ui/word-citations.mjs', 3],
  ['tests/stress/ui/word-controls.mjs', 4],
  ['tests/stress/ui/word-restrictions.mjs', 4],
  ['tests/stress/ui/word-paragraphs.mjs', 2],
  ['tests/stress/ui/word-lists.mjs', 2],
  ['tests/stress/ui/word-link.mjs', 4],
  ['tests/stress/ui/word-table-styles.mjs', 2],
  ['tests/stress/ui/word-table-cells.mjs', 3],
  ['tests/stress/ui/word-page-layout.mjs', 3],
  ['tests/stress/ui/word-page-size.mjs', 1],
  ['tests/stress/ui/sheets-shapes.mjs', 1],
  ['tests/stress/ui/updater-linux.mjs', 1],
]
// Tests of shared documents, longest first. Each starts its own relay (startRelay in ui/harness.mjs),
// so `--sharing` runs them instead of `all`, after `cargo build -p collab-relay` in src-tauri. CI
// does it in one job, since only that one has to have the relay.
const sharing = [
  ['tests/stress/ui/collab-stop.mjs', 41],
  ['tests/stress/ui/agents-together.mjs', 29],
  ['tests/stress/ui/collab-resume-file.mjs', 30],
  ['tests/stress/ui/collab-reconnect.mjs', 22],
  ['tests/stress/ui/collab-resume-guest.mjs', 20],
  ['tests/stress/ui/collab-resume-list.mjs', 20],
  ['tests/stress/ui/agents-editing.mjs', 16],
  ['tests/stress/ui/agents-undo.mjs', 15],
  ['tests/stress/ui/collab-resume-copies.mjs', 15],
  ['tests/stress/ui/collab-resume.mjs', 12],
  ['tests/stress/ui/collab-two-histories.mjs', 12],
  ['tests/stress/ui/agents-ask.mjs', 11],
  ['tests/stress/ui/agents-kept-out-shared.mjs', 11],
  ['tests/stress/ui/collab-conflicts.mjs', 11],
  ['tests/stress/ui/agents.mjs', 8],
  ['tests/stress/ui/collab-remove.mjs', 8],
  ['tests/stress/ui/collab.mjs', 8],
  ['tests/stress/ui/collab-slide-list.mjs', 8],
  ['tests/stress/ui/collab-comments.mjs', 7],
  ['tests/stress/ui/agents-unshared.mjs', 6],
  ['tests/stress/ui/collab-unsaved.mjs', 6],
  ['tests/stress/ui/collab-handover.mjs', 9],
  ['tests/stress/ui/collab-handover-back.mjs', 9],
  ['tests/stress/ui/collab-handover-unsaved.mjs', 6],
  ['tests/stress/ui/collab-going-on.mjs', 15],
  ['tests/stress/ui/collab-caret.mjs', 6],
  ['tests/stress/ui/collab-file.mjs', 4],
  ['tests/stress/ui/agents-batch.mjs', 3],
  ['tests/stress/ui/agents-check.mjs', 3],
  ['tests/stress/ui/agents-style-chaining.mjs', 2],
]
const shardArg = process.argv.find((a) => a.startsWith('--shard='))?.slice(8)
const shard = shardArg?.split('/').map(Number)
if (shardArg !== undefined && !(/^\d{1,3}\/\d{1,3}$/.test(shardArg) && shard[0] >= 1 && shard[0] <= shard[1])) {
  throw new Error('--shard=<k>/<n>, whole numbers with 1 ≤ k ≤ n')
}
/** Splits `tests` into `count` parts, each test into the shortest part so far. */
function split(tests, count) {
  const parts = Array.from({ length: count }, () => ({ seconds: 0, tests: [] }))
  for (const test of [...tests].sort((a, b) => b[1] - a[1])) {
    const part = parts.reduce((a, b) => (b.seconds < a.seconds ? b : a))
    part.seconds += test[1]
    part.tests.push(test)
  }
  return parts.map((p) => p.tests)
}
const chosen = (process.argv.includes('--sharing') ? sharing : shard ? split(all, shard[1])[shard[0] - 1] : all).map(([script]) => script)
if (!chosen.length) throw new Error(`--shard=${shard.join('/')} selects no tests`)
// With BROWSER_TEST_RESULTS=<file>, each test that passes is written there with everything it used,
// and with BROWSER_TEST_REUSE=1 as well, one whose pass is there and still holds isn't run.
const results = process.env.BROWSER_TEST_RESULTS ? resultsFor(process.env.BROWSER_TEST_RESULTS) : null
const reused = new Set(results && process.env.BROWSER_TEST_REUSE === '1' ? results.reusable(chosen) : [])
// One of them runs anyway, another one each commit, so a pass that shouldn't have been reused shows.
const recheck = results?.pick([...reused], process.env.GITHUB_SHA ?? '')
if (recheck) reused.delete(recheck)
const scripts = chosen.filter((script) => !reused.has(script))
// ui/harness.mjs is shared setup, not a test.
// Browser tests kept out of `all` and `sharing`, each with why. scripts/check-repo-files.mjs requires every
// tests/stress/{ui,native}/*.mjs file except ui/harness.mjs to appear in one of the three.
export const notInCI = [
  ['tests/stress/ui/sheets-clipboard.mjs', 'not yet triaged'],
  ['tests/stress/ui/web-p2p.mjs', 'needs internet access, the relay with --p2p, and a separate VITE_WEB=1 preview'],
  ['tests/stress/native/pdf-insert-irs-forms.mjs', 'needs the IRS W-9 and 1040 from corpus/manifest.tsv'],
  ['tests/stress/native/pdf-unchanged.mjs', 'needs external signed GPO PDF from corpus/manifest.tsv'],
]

const children = new Set()
const browserSlots = new Set()
const detached = process.platform !== 'win32'
let interrupted = false
let shuttingDown = false
const cancelPending = new Set()

function unrefDelay(ms, value) {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(value), ms)
    timer.unref()
  })
}

function kill(child, signal = 'SIGKILL') {
  if (!child?.pid) return
  try {
    if (detached) process.kill(-child.pid, signal)
    else if (process.platform === 'win32') spawnSync('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore' })
    else child.kill(signal)
  } catch (error) {
    if (error.code !== 'ESRCH') throw error
  }
}

function cancelAllPending(reason) {
  for (const cancel of cancelPending) cancel(reason)
  cancelPending.clear()
}

for (const signal of ['SIGINT', 'SIGTERM']) {
  process.on(signal, () => {
    interrupted = true
    shuttingDown = true
    process.exitCode = signal === 'SIGINT' ? 130 : 143
    cancelAllPending(new Error(`Interrupted by ${signal}`))
    for (const child of children) kill(child)
  })
}

// With `output`, the child's output is collected there instead of printed, so tests running at
// the same time don't interleave their lines.
function launch(args, env = {}, output, ipc = false) {
  const child = spawn(process.execPath, args, {
    cwd: root,
    env: { ...process.env, ...env },
    stdio: ipc ? ['ignore', 'inherit', 'inherit', 'ipc'] : output ? ['ignore', 'pipe', 'pipe'] : 'inherit',
    detached,
  })
  children.add(child)
  if (output) {
    child.stdout.on('data', (chunk) => output.push(chunk))
    child.stderr.on('data', (chunk) => output.push(chunk))
  }
  const finished = new Promise((resolve, reject) => {
    child.once('error', reject)
    child.once('exit', (code, signal) => resolve({ code, signal }))
  })
  // The last output can arrive after the exit.
  const closed = once(child, 'close').catch(() => {})
  return { child, finished, closed }
}

async function checkPort(port) {
  const probe = createServer()
  try {
    const listening = once(probe, 'listening')
    probe.listen(port, host)
    await listening
  } catch (error) {
    throw new Error(`Preview port ${port} is unavailable; stop the existing server or set WRITAN_PORT.`, { cause: error })
  } finally {
    if (probe.listening) await new Promise((resolve) => probe.close(resolve))
  }
}

async function ready(server, url) {
  const deadline = Date.now() + 30_000
  while (Date.now() < deadline && !interrupted && !shuttingDown) {
    if (server.exitCode !== null || server.signalCode !== null) throw new Error('Vite preview exited before it was ready')
    try {
      const response = await fetch(url, { signal: AbortSignal.timeout(1000) })
      await response.body?.cancel()
      if (response.ok) return
    } catch {}
    await unrefDelay(100)
  }
  throw new Error('Vite preview did not become ready within 30 seconds')
}

// Prefer Playwright's lightweight chromium-headless-shell binary (what `chromium.launch()` uses
// by default) and fall back to full `chromium.executablePath()` when only full Chrome is present.
function resolveChromiumExecutable() {
  const full = chromium.executablePath()
  let dir = dirname(full)
  for (let i = 0; i < 6; i++) {
    const match = /^chromium-(\d+)$/.exec(basename(dir))
    if (match) {
      const shellRoot = join(dirname(dir), `chromium_headless_shell-${match[1]}`)
      if (existsSync(shellRoot)) {
        const exeName = process.platform === 'win32' ? 'chrome-headless-shell.exe' : 'chrome-headless-shell'
        for (const entry of readdirSync(shellRoot)) {
          const candidate = join(shellRoot, entry, exeName)
          if (existsSync(candidate)) return candidate
        }
      }
      break
    }
    const parent = dirname(dir)
    if (parent === dir) break
    dir = parent
  }
  return full
}

const chromeExecutable = resolveChromiumExecutable()
const CHROMIUM_ARGS = [
  '--headless',
  '--no-startup-window',
  '--no-sandbox',
  '--disable-dev-shm-usage',
  '--enable-precise-memory-info',
  '--force-color-profile=srgb',
  '--hide-scrollbars',
  '--mute-audio',
  '--no-first-run',
  '--no-default-browser-check',
  '--disable-background-networking',
  '--disable-background-timer-throttling',
  '--disable-backgrounding-occluded-windows',
  '--disable-renderer-backgrounding',
  '--disable-extensions',
  '--disable-component-extensions-with-background-pages',
  '--disable-sync',
  '--disable-popup-blocking',
  '--enable-unsafe-swiftshader',
  '--remote-debugging-port=0',
]

async function closeBrowserSlot(slot, force = false) {
  if (!slot) return
  browserSlots.delete(slot)
  if (slot.child.exitCode === null && slot.child.signalCode === null) {
    if (force) {
      kill(slot.child, 'SIGKILL')
    } else {
      kill(slot.child, 'SIGTERM')
      const exited = await Promise.race([slot.finished.then(() => true), unrefDelay(1_500, false)])
      if (!exited) kill(slot.child, 'SIGKILL')
    }
  }
  children.delete(slot.child)
  await Promise.race([slot.closed, unrefDelay(1_000)])
  rmSync(slot.profileDir, { recursive: true, force: true })
}

async function launchBrowserSlot() {
  if (interrupted || shuttingDown) return null
  const profileDir = mkdtempSync(join(tmpdir(), 'writan-browser-'))
  const child = spawn(chromeExecutable, [...CHROMIUM_ARGS, `--user-data-dir=${profileDir}`], {
    cwd: root,
    stdio: ['ignore', 'ignore', 'pipe'],
    detached,
  })
  children.add(child)
  const finished = new Promise((resolve) => {
    child.once('error', (error) => resolve({ code: null, signal: null, error }))
    child.once('exit', (code, signal) => resolve({ code, signal }))
  })
  const closed = once(child, 'close').catch(() => {})
  const slot = { child, finished, closed, profileDir, wsUrl: null, cdpPort: null }
  browserSlots.add(slot)

  try {
    const endpoint = await new Promise((resolve, reject) => {
      let stderr = ''
      let settled = false
      const done = (fn, value) => {
        if (settled) return
        settled = true
        clearTimeout(launchTimer)
        cancelPending.delete(onCancel)
        child.stderr.off('data', onData)
        fn(value)
      }
      const onCancel = (reason) => done(reject, reason)
      const onData = (chunk) => {
        stderr += chunk.toString('utf8')
        const match = stderr.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:(\d+)\/devtools\/browser\/\S+)/)
        if (match) done(resolve, { wsUrl: match[1], cdpPort: Number(match[2]) })
      }
      const launchTimer = setTimeout(() => {
        done(reject, new Error(`Chromium did not expose DevTools within 30s\n${stderr.slice(-500)}`))
      }, 30_000)
      launchTimer.unref()
      cancelPending.add(onCancel)
      child.stderr.on('data', onData)
      finished.then(({ code, signal, error }) => {
        done(reject, error ?? new Error(`Chromium exited during startup (${code ?? signal})\n${stderr.slice(-500)}`))
      })
    })
    // Drain stderr after startup so Chromium never blocks on a full pipe buffer.
    child.stderr.resume()
    slot.wsUrl = endpoint.wsUrl
    slot.cdpPort = endpoint.cdpPort
    if (interrupted || shuttingDown) {
      await closeBrowserSlot(slot, true)
      return null
    }
    return slot
  } catch (error) {
    await closeBrowserSlot(slot, true)
    throw error
  }
}

async function isSlotHealthy(slot) {
  if (!slot || slot.child.exitCode !== null || slot.child.signalCode !== null) return false
  try {
    const response = await fetch(`http://${host}:${slot.cdpPort}/json/list`, { signal: AbortSignal.timeout(2_000) })
    if (!response.ok) return false
    const targets = await response.json()
    return Array.isArray(targets) && targets.length === 0
  } catch {
    return false
  }
}

const started = performance.now()
let passed = 0
let failed = 0
try {
  if (!existsSync(new URL('../dist/index.html', import.meta.url))) {
    throw new Error('Missing build. Run npm run build:test first.')
  }
  for (const script of reused) console.log(`SAME ${script} (passed on main with everything it uses the same)`)
  if (recheck) console.log(`Running ${recheck} although its pass could be reused, to check that`)

  const queue = [...scripts]
  const poolSize = Math.min(jobs, queue.length)
  // One preview server, or one for each browser when results are kept, so it's known which test
  // asked for which of the build's files.
  const servers = await Promise.all(Array.from({ length: results ? poolSize : 1 }, async (_, i) => {
    await checkPort(port + i)
    const asked = new Set()
    const server = results
      ? launch(['scripts/perf-serve.mjs', fileURLToPath(new URL('../dist', import.meta.url)), String(port + i)], {}, undefined, true)
      : launch(['node_modules/vite/bin/vite.js', 'preview', '--host', host, '--port', String(port), '--strictPort'])
    if (results) server.child.on('message', ({ path }) => asked.add(path))
    return { ...server, asked, url: `http://${host}:${port + i}/` }
  }))
  const stopped = Promise.race(servers.map((server) => server.finished)).then(() => { throw new Error('Vite preview stopped during browser tests') })
  stopped.catch(() => {})
  // Launch the Chromium pool while Vite preview warms up. If preview fails, settle and tear down
  // every started slot cleanly.
  const startupResults = await Promise.allSettled([
    Promise.all(servers.map((server) => ready(server.child, server.url))),
    ...Array.from({ length: poolSize }, () => launchBrowserSlot()),
  ])
  const startupFailure = startupResults.find((r) => r.status === 'rejected')
  if (startupFailure) throw startupFailure.reason
  const initialSlots = startupResults.slice(1).map((r) => r.value)

  async function runOne(script, slot, { asked, url }) {
    const start = performance.now()
    const trace = results?.start(script)
    asked.clear()
    const args = [...(trace ? ['--import', './scripts/trace-inputs.mjs'] : []), ...(script.includes('/native/') ? [script, url, 'chromium'] : [script])]
    const output = []
    const test = launch(
      args,
      { WRITAN_URL: url, ENGINE: 'chromium', WRITAN_BROWSER_CDP: slot.wsUrl, ...(trace && { WRITAN_TRACE: trace }) },
      jobs > 1 ? output : undefined,
    )
    let timedOut = false
    const timer = setTimeout(() => {
      timedOut = true
      kill(test.child)
      kill(slot.child)
    }, timeout)
    timer.unref()
    let result
    try {
      result = await Promise.race([test.finished, stopped])
    } finally {
      clearTimeout(timer)
      // Give Playwright's driver child a brief moment to remove its temp artifacts dir after the
      // test process exits cleanly before force-killing any stragglers in the process group.
      if (!timedOut && result) await Promise.race([test.closed, unrefDelay(500)])
      kill(test.child)
      children.delete(test.child)
      await Promise.race([test.closed, unrefDelay(1_000)])
      if (output.length) process.stdout.write(Buffer.concat(output))
    }
    const ok = result.code === 0 && !timedOut
    if (ok) results?.passed(script, asked)
    if (ok) passed++
    else failed++
    const detail = timedOut ? 'timed out after 180s' : `exit ${result.code ?? result.signal}`
    console.log(`${ok ? 'PASS' : 'FAIL'} ${script} (${((performance.now() - start) / 1000).toFixed(2)}s, ${detail})`)
    return { ok, timedOut }
  }

  await Promise.all(initialSlots.map(async (initialSlot, i) => {
    let slot = initialSlot
    try {
      while (queue.length && !interrupted && !shuttingDown) {
        const script = queue.shift()
        if (!slot) slot = await launchBrowserSlot()
        if (!slot || interrupted || shuttingDown) break
        const { ok, timedOut } = await runOne(script, slot, servers[results ? i : 0])
        if (!interrupted && !shuttingDown && (!ok || timedOut || !(await isSlotHealthy(slot)))) {
          await closeBrowserSlot(slot, timedOut)
          slot = null
        }
      }
    } finally {
      if (slot) await closeBrowserSlot(slot, interrupted || shuttingDown)
    }
  }))
} catch (error) {
  failed++
  console.error(`FAIL browser runner: ${error.message}`)
} finally {
  shuttingDown = true
  cancelAllPending(new Error('Browser runner shutting down'))
  await Promise.allSettled([...browserSlots].map((slot) => closeBrowserSlot(slot, true)))
  for (const child of children) kill(child)
  if (!interrupted) process.exitCode = failed ? 1 : 0
  results?.save()
  console.log(`Browser tests: ${passed} passed, ${failed} failed${results ? `, ${reused.size} reused` : ''} (${((performance.now() - started) / 1000).toFixed(2)}s)`)
}
