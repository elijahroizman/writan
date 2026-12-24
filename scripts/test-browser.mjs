import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs'
import { createServer } from 'node:net'
import { availableParallelism, tmpdir } from 'node:os'
import { basename, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { chromium } from 'playwright'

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
  ['tests/stress/ui/server-unsaved-races.mjs', 98],
  ['tests/stress/ui/server-unsaved.mjs', 98],
  ['tests/stress/ui/save-conflicts.mjs', 74],
  ['tests/stress/ui/pdf-nap.mjs', 53],
  ['tests/stress/ui/server-unsaved-kinds.mjs', 47],
  ['tests/stress/ui/recovery-open-cell.mjs', 45],
  ['tests/stress/ui/offline-ocr.mjs', 37],
  ['tests/stress/ui/recovery-oplog.mjs', 32],
  ['tests/stress/ui/pdf-recovery-wal.mjs', 31],
  ['tests/stress/ui/security.mjs', 30],
  ['tests/stress/ui/editor-focus.mjs', 30],
  ['tests/stress/ui/star-prompt.mjs', 29],
  ['tests/stress/ui/pdf-turned-notes.mjs', 29],
  ['tests/stress/ui/pdf-other-letters.mjs', 28],
  ['tests/stress/ui/collab-guest-quit.mjs', 26],
  ['tests/stress/ui/window-size.mjs', 25],
  ['tests/stress/ui/latex-preview.mjs', 24],
  ['tests/stress/ui/pdf-vector-export.mjs', 24],
  ['tests/stress/ui/home-previews.mjs', 22],
  ['tests/stress/ui/quit-failed.mjs', 20],
  ['tests/stress/ui/pdf-comments-fields.mjs', 18],
  ['tests/stress/ui/analytics.mjs', 17],
  ['tests/stress/ui/markdown-read-only.mjs', 16],
  ['tests/stress/ui/layout-check.mjs', 16],
  ['tests/stress/ui/nasty.mjs', 16],
  ['tests/stress/ui/pdf-duplicate-form.mjs', 15],
  ['tests/stress/ui/update-restart.mjs', 15],
  ['tests/stress/ui/update-latest.mjs', 14],
  ['tests/stress/ui/slides-animations.mjs', 14],
  ['tests/stress/ui/pdf-select-drag-down.mjs', 14],
  ['tests/stress/ui/pdf-comments-kept.mjs', 14],
  ['tests/stress/ui/bundle-loading.mjs', 13],
  ['tests/stress/ui/word-writing.mjs', 13],
  ['tests/stress/ui/version-history.mjs', 12],
  ['tests/stress/ui/pdf-signed.mjs', 12],
  ['tests/stress/ui/pdf-comments.mjs', 12],
  ['tests/stress/ui/pdf-selection.mjs', 11],
  ['tests/stress/ui/onboarding.mjs', 11],
  ['tests/stress/native/save-conflict.mjs', 11],
  ['tests/stress/ui/markdown-paste-picture.mjs', 10],
  ['tests/stress/ui/person-name.mjs', 10],
  ['tests/stress/native/pdf-flatten.mjs', 10],
  ['tests/stress/ui/session.mjs', 9],
  ['tests/stress/ui/word-comments.mjs', 9],
  ['tests/stress/ui/pdf-layer-copies.mjs', 9],
  ['tests/stress/ui/word-on-demand.mjs', 9],
  ['tests/stress/ui/servers.mjs', 9],
  ['tests/stress/ui/datasafety.mjs', 9],
  ['tests/stress/ui/save-dialogs.mjs', 8],
  ['tests/stress/ui/themes.mjs', 8],
  ['tests/stress/ui/dark-pages.mjs', 8],
  ['tests/stress/ui/remote-files.mjs', 8],
  ['tests/stress/ui/pdf-missing-fonts.mjs', 8],
  ['tests/stress/ui/render-report.mjs', 8],
  ['tests/stress/ui/slides-presenter.mjs', 8],
  ['tests/stress/ui/part-history.mjs', 7],
  ['tests/stress/ui/track-changes-recording.mjs', 7],
  ['tests/stress/ui/word-page-size.mjs', 7],
  ['tests/stress/ui/word-spelling.mjs', 6],
  ['tests/stress/ui/pdf-form-summary.mjs', 6],
  ['tests/stress/ui/shared-with-me.mjs', 6],
  ['tests/stress/ui/spelling-everywhere.mjs', 6],
  ['tests/stress/ui/pdf-turned-fields.mjs', 6],
  ['tests/stress/ui/image-set.mjs', 6],
  ['tests/stress/ui/omarchy-theme.mjs', 6],
  ['tests/stress/ui/pdf-text-select.mjs', 5],
  ['tests/stress/ui/markdown-preview.mjs', 5],
  ['tests/stress/ui/word-drawings.mjs', 5],
  ['tests/stress/ui/ux-regressions.mjs', 5],
  ['tests/stress/ui/pdf-photo-pages.mjs', 5],
  ['tests/stress/ui/tab-overflow.mjs', 5],
  ['tests/stress/ui/sheets-freeze.mjs', 5],
  ['tests/stress/ui/edit-picture.mjs', 5],
  ['tests/stress/ui/pdf-comments-odd.mjs', 5],
  ['tests/stress/ui/pdf-layer-fields.mjs', 5],
  ['tests/stress/ui/pdf-notes-files-layers.mjs', 4],
  ['tests/stress/ui/join-version.mjs', 4],
  ['tests/stress/ui/join-words.mjs', 4],
  ['tests/stress/ui/sheets-basics.mjs', 4],
  ['tests/stress/ui/pdf-to-word.mjs', 4],
  ['tests/stress/ui/frontend.mjs', 4],
  ['tests/stress/ui/slides-looks.mjs', 4],
  ['tests/stress/ui/office-paste-picture.mjs', 4],
  ['tests/stress/ui/dialog-tab.mjs', 4],
  ['tests/stress/ui/office-file-types.mjs', 4],
  ['tests/stress/ui/slides-keyboard.mjs', 4],
  ['tests/stress/ui/slides-text.mjs', 4],
  ['tests/stress/ui/pdf-form-limits.mjs', 4],
  ['tests/stress/ui/latex-math.mjs', 4],
  ['tests/stress/ui/tracked-changes-reads.mjs', 4],
  ['tests/stress/ui/pdf-form-save.mjs', 4],
  ['tests/stress/native/pdf-insert-files.mjs', 4],
  ['tests/stress/ui/sheets-sort-filter.mjs', 4],
  ['tests/stress/ui/word-newsletter.mjs', 4],
  ['tests/stress/ui/linked-excel.mjs', 4],
  ['tests/stress/ui/pdf-layers.mjs', 4],
  ['tests/stress/ui/image-formats.mjs', 3],
  ['tests/stress/ui/css-fonts.mjs', 3],
  ['tests/stress/ui/slides-theme-content.mjs', 3],
  ['tests/stress/ui/excel-visuals.mjs', 3],
  ['tests/stress/ui/word-double-click.mjs', 3],
  ['tests/stress/ui/pdf-xfa.mjs', 3],
  ['tests/stress/ui/slides-video.mjs', 3],
  ['tests/stress/ui/sheets-rtl.mjs', 3],
  ['tests/stress/ui/editor-subscriptions.mjs', 3],
  ['tests/stress/ui/slides-empty-bullet-output.mjs', 3],
  ['tests/stress/ui/sheets-autofill.mjs', 3],
  ['tests/stress/ui/slides-objects.mjs', 3],
  ['tests/stress/ui/pdf-jpx-small.mjs', 2],
  ['tests/stress/ui/pdf-undrawn-page.mjs', 2],
  ['tests/stress/ui/slides-shadows.mjs', 2],
  ['tests/stress/ui/word-looks.mjs', 2],
  ['tests/stress/ui/pdf-damaged.mjs', 2],
  ['tests/stress/ui/csv-encoding.mjs', 2],
  ['tests/stress/ui/tracked-changes.mjs', 2],
  ['tests/stress/ui/slides-clipboard.mjs', 2],
  ['tests/stress/ui/updater.mjs', 2],
  ['tests/stress/ui/new-presentation.mjs', 2],
  ['tests/stress/ui/csv-numbers.mjs', 2],
  ['tests/stress/ui/slides-chart.mjs', 2],
  ['tests/stress/ui/circular-reference.mjs', 2],
  ['tests/stress/ui/formula-help-focus.mjs', 2],
  ['tests/stress/ui/sheet-rename.mjs', 2],
  ['tests/stress/ui/sheets-kept-results.mjs', 2],
  ['tests/stress/ui/sheets-viewport.mjs', 2],
  ['tests/stress/ui/excel-formulas.mjs', 2],
  ['tests/stress/ui/themes-folder.mjs', 2],
  ['tests/stress/ui/legacy-ppt.mjs', 2],
  ['tests/stress/native/pdf-page-select.mjs', 2],
  ['tests/stress/ui/sheets-shapes.mjs', 2],
  ['tests/stress/ui/row-header-menu.mjs', 2],
  ['tests/stress/ui/pdf-close-focused-field.mjs', 2],
  ['tests/stress/ui/reload.mjs', 2],
  ['tests/stress/ui/updater-linux.mjs', 2],
  ['tests/stress/ui/hidden-sheets.mjs', 2],
]
// Tests of shared documents, longest first. Each starts its own relay (startRelay in ui/harness.mjs),
// so `--sharing` runs them instead of `all`, after `cargo build -p collab-relay` in src-tauri. CI
// does it in one job, since only that one has to have the relay.
const sharing = [
  ['tests/stress/ui/collab-stop.mjs', 74],
  ['tests/stress/ui/collab-reconnect.mjs', 36],
  ['tests/stress/ui/agents-together.mjs', 32],
  ['tests/stress/ui/agents-editing.mjs', 19],
  ['tests/stress/ui/agents-undo.mjs', 16],
  ['tests/stress/ui/agents-ask.mjs', 13],
  ['tests/stress/ui/agents-unshared.mjs', 12],
  ['tests/stress/ui/agents.mjs', 11],
  ['tests/stress/ui/collab-file.mjs', 10],
  ['tests/stress/ui/collab-conflicts.mjs', 9],
  ['tests/stress/ui/collab-remove.mjs', 9],
  ['tests/stress/ui/collab-pictures.mjs', 7],
  ['tests/stress/ui/collab.mjs', 7],
  ['tests/stress/ui/collab-comments.mjs', 7],
  ['tests/stress/ui/agents-batch.mjs', 6],
  ['tests/stress/ui/agents-check.mjs', 5],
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
const scripts = (process.argv.includes('--sharing') ? sharing : shard ? split(all, shard[1])[shard[0] - 1] : all).map(([script]) => script)
if (!scripts.length) throw new Error(`--shard=${shard.join('/')} selects no tests`)
// ui/harness.mjs is shared setup, not a test.
// Browser tests kept out of `all` and `sharing`, each with why. scripts/check-repo-files.mjs requires every
// tests/stress/{ui,native}/*.mjs file except ui/harness.mjs to appear in one of the three.
export const notInCI = [
  ['tests/stress/ui/comments-undo.mjs', 'not yet triaged'],
  ['tests/stress/ui/convert-and-bundle.mjs', 'not yet triaged'],
  ['tests/stress/ui/offline-ocr-accuracy.mjs', 'runs in its own CI step after downloading OCR language packs'],
  ['tests/stress/ui/sheets-clipboard.mjs', 'not yet triaged'],
  ['tests/stress/ui/web-guest.mjs', 'needs the relay and a separate VITE_WEB=1 preview'],
  ['tests/stress/ui/web-p2p.mjs', 'needs internet access, the relay with --p2p, and a separate VITE_WEB=1 preview'],
  ['tests/stress/native/pdf-rotate-note.mjs', 'not yet triaged'],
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
function launch(args, env = {}, output) {
  const child = spawn(process.execPath, args, {
    cwd: root,
    env: { ...process.env, ...env },
    stdio: output ? ['ignore', 'pipe', 'pipe'] : 'inherit',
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

async function checkPort() {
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

async function ready(server) {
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
    throw new Error('Missing build. Run VITE_TEST_HOOKS=1 npm run build first.')
  }
  await checkPort()
  const server = launch(['node_modules/vite/bin/vite.js', 'preview', '--host', host, '--port', String(port), '--strictPort'])
  const stopped = server.finished.then(() => { throw new Error('Vite preview stopped during browser tests') })
  stopped.catch(() => {})

  const queue = [...scripts]
  const poolSize = Math.min(jobs, queue.length)
  // Launch the Chromium pool while Vite preview warms up. If preview fails, settle and tear down
  // every started slot cleanly.
  const startupResults = await Promise.allSettled([
    ready(server.child),
    ...Array.from({ length: poolSize }, () => launchBrowserSlot()),
  ])
  const startupFailure = startupResults.find((r) => r.status === 'rejected')
  if (startupFailure) throw startupFailure.reason
  const initialSlots = startupResults.slice(1).map((r) => r.value)

  async function runOne(script, slot) {
    const start = performance.now()
    const args = script.includes('/native/') ? [script, url, 'chromium'] : [script]
    const output = []
    const test = launch(
      args,
      { WRITAN_URL: url, ENGINE: 'chromium', WRITAN_BROWSER_CDP: slot.wsUrl },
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
    if (ok) passed++
    else failed++
    const detail = timedOut ? 'timed out after 180s' : `exit ${result.code ?? result.signal}`
    console.log(`${ok ? 'PASS' : 'FAIL'} ${script} (${((performance.now() - start) / 1000).toFixed(2)}s, ${detail})`)
    return { ok, timedOut }
  }

  await Promise.all(initialSlots.map(async (initialSlot) => {
    let slot = initialSlot
    try {
      while (queue.length && !interrupted && !shuttingDown) {
        const script = queue.shift()
        if (!slot) slot = await launchBrowserSlot()
        if (!slot || interrupted || shuttingDown) break
        const { ok, timedOut } = await runOne(script, slot)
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
  console.log(`Browser tests: ${passed} passed, ${failed} failed (${((performance.now() - started) / 1000).toFixed(2)}s)`)
}
