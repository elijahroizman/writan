// Compares the real iOS Simulator app between two Release builds (main vs this PR) on one macOS
// machine, reusing the alternating pair runner, thresholds, and Markdown report from
// `scripts/perf-compare-lib.mjs`.
//
// Usage:
//   node scripts/perf-compare-ios.mjs [--udid=<UDID>] [--runner-dir=<path>] <main App.app> <this App.app>
import { spawn, spawnSync } from 'node:child_process'
import { createHash, randomBytes } from 'node:crypto'
import { once } from 'node:events'
import {
  appendFileSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
} from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  FIRST_PAIRS,
  MORE_PAIRS,
  PEAK_MEM_METRIC,
  createResults,
  formatReport,
  msMetric,
  runPairedScenarios,
} from './perf-compare-lib.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const MAIN_BUNDLE_ID = 'com.eliroizman.writan.perfmain'
const HEAD_BUNDLE_ID = 'com.eliroizman.writan.perfhead'
const APP_BUNDLES = [MAIN_BUNDLE_ID, HEAD_BUNDLE_ID]
const RUNNER_BUNDLES = [
  MAIN_BUNDLE_ID,
  HEAD_BUNDLE_ID,
  'com.eliroizman.writan.perfhost',
  'com.eliroizman.writan.perfrunner.xctrunner',
]
const SESSION_START_TIMEOUT_MS = 180_000
const RUN_TIMEOUT_MS = 90_000
const ALLOWED_HEAD_FAILURES = 1
const MAX_BUFFER = 16 * 1024 * 1024
const MAX_BODY_BYTES = 1024 * 1024

// Same relaxed macOS thresholds as WebKit on macOS (`ratio >= 1.5`, doubled floor) and the same
// peak memory threshold as Chromium on Linux (`ratio = 1.25`, `floor = 40 MB`).
const ms = (key, floor, ratio = 1.25) => msMetric(key, floor, ratio, true)

export const SCENARIOS = [
  {
    name: 'iOS normal Word document',
    test: 'PerfRunner/PerfTests/testPerfSession',
    file: 'normal-document.docx',
    docName: 'Normal Document.docx',
    docTitle: 'Normal Document',
    firstToken: 'token000x0',
    marker: 'writaniosperf',
    metrics: [
      ms('launchMs', 50),
      ms('openMs', 50),
      ms('typingMs', 50),
      ms('scrollMs', 50),
      ms('saveMs', 40),
      PEAK_MEM_METRIC,
    ],
  },
]

function parseArgs(argv) {
  let udid = process.env.IOS_PERF_UDID || ''
  let runnerDir = ''
  const positional = []
  for (const arg of argv) {
    if (arg.startsWith('--udid=')) udid = arg.slice(7)
    else if (arg.startsWith('--runner-dir=')) runnerDir = resolve(arg.slice(13))
    else if (arg.startsWith('--')) throw new Error(`Unknown option: ${arg}`)
    else positional.push(resolve(arg))
  }
  if (positional.length !== 2) {
    throw new Error(
      'Usage: node scripts/perf-compare-ios.mjs [--udid=<UDID>] [--runner-dir=<path>] <main App.app> <this App.app>',
    )
  }
  for (const app of positional) {
    if (!existsSync(join(app, 'Info.plist'))) throw new Error(`Missing iOS app bundle: ${app}`)
  }
  return { udid, runnerDir, mainApp: positional[0], headApp: positional[1] }
}

function runChecked(cmd, args, opts = {}) {
  const res = spawnSync(cmd, args, { cwd: root, encoding: 'utf8', maxBuffer: MAX_BUFFER, ...opts })
  if (res.error) throw res.error
  if (res.status !== 0) {
    const detail = `${res.stdout ?? ''}\n${res.stderr ?? ''}`.trim().split('\n').slice(-20).join('\n')
    throw new Error(`${cmd} ${args.join(' ')} failed (${res.signal ?? `exit ${res.status}`})\n${detail}`)
  }
  return res
}

function sleepMs(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms)
}

function killGroup(child, signal = 'SIGKILL') {
  try {
    if (child.group && child.pid) process.kill(-child.pid, signal)
    else child.kill(signal)
  } catch {}
}

/**
 * Selects or creates an iPhone simulator for this comparison run. Local runs always create a
 * disposable simulator so existing simulators and their documents are never touched. Ephemeral CI
 * runners reuse an existing pre-initialized iPhone simulator when one is available (still guarded
 * after boot) to avoid first-boot data-migration overhead.
 */
function prepareSimulator(explicitUdid) {
  if (explicitUdid) {
    console.log(`Using explicit simulator: ${explicitUdid}`)
    return { udid: explicitUdid, disposable: false }
  }
  const runtimes = JSON.parse(runChecked('xcrun', ['simctl', 'list', 'runtimes', 'available', '-j']).stdout).runtimes ?? []
  const iosRuntimes = runtimes
    .filter((r) => r.isAvailable && r.identifier?.startsWith('com.apple.CoreSimulator.SimRuntime.iOS-'))
    .sort((a, b) => String(b.version).localeCompare(String(a.version), undefined, { numeric: true }))
  if (!iosRuntimes.length) throw new Error('No available iOS Simulator runtime found')
  const runtime = iosRuntimes[0]

  if (process.env.CI === 'true') {
    const devicesByRuntime =
      JSON.parse(runChecked('xcrun', ['simctl', 'list', 'devices', 'available', '-j']).stdout).devices ?? {}
    for (const candidateRuntime of iosRuntimes) {
      const iphones = (devicesByRuntime[candidateRuntime.identifier] ?? []).filter(
        (d) => d.isAvailable && /iPhone/i.test(d.name),
      )
      const preferred =
        iphones.find((d) => /^iPhone (17|16|15)$/.test(d.name)) ??
        iphones.find((d) => /^iPhone \d+$/.test(d.name)) ??
        iphones.find((d) => !/SE|mini/i.test(d.name)) ??
        iphones[0]
      if (preferred) {
        console.log(`Using pre-existing CI simulator: ${preferred.name} (${candidateRuntime.name}, ${preferred.udid})`)
        return { udid: preferred.udid, disposable: false }
      }
    }
  }

  const deviceTypes = JSON.parse(runChecked('xcrun', ['simctl', 'list', 'devicetypes', '-j']).stdout).devicetypes ?? []
  const iphones = deviceTypes.filter((d) => /iPhone/i.test(d.name))
  const preferredType =
    iphones.find((d) => /^iPhone (17|16|15)$/.test(d.name)) ??
    iphones.find((d) => /^iPhone \d+$/.test(d.name)) ??
    iphones.find((d) => !/SE|mini/i.test(d.name)) ??
    iphones[0]
  if (!preferredType) throw new Error('No iPhone simulator device type found')

  const name = `WritanPerf-${process.pid}`
  const udid = runChecked('xcrun', ['simctl', 'create', name, preferredType.identifier, runtime.identifier]).stdout.trim()
  console.log(`Created disposable simulator: ${name} (${preferredType.name}, ${runtime.name}, ${udid})`)
  return { udid, disposable: true }
}

function startBootSimulator(udid, activeChildren) {
  const proc = spawn('xcrun', ['simctl', 'boot', udid], { stdio: ['ignore', 'pipe', 'pipe'] })
  let err = ''
  proc.stderr.on('data', (c) => (err += c))
  activeChildren.add(proc)
  const done = new Promise((resolveDone) => {
    let settled = false
    const finish = (result) => {
      if (settled) return
      settled = true
      activeChildren.delete(proc)
      resolveDone(result)
    }
    proc.once('error', (spawnErr) => finish({ code: null, signal: null, err: spawnErr.message, spawnErr }))
    proc.once('close', (code, signal) => finish({ code, signal, err }))
  })
  return { proc, done }
}

async function finishBootSimulator(udid, bootHandle) {
  const { code, signal, err, spawnErr } = await bootHandle.done
  if (spawnErr) throw new Error(`simctl boot failed to spawn: ${spawnErr.message}`)
  if ((code !== 0 || signal) && !/Unable to boot device in current state: Booted/.test(err)) {
    throw new Error(`simctl boot failed (${signal ?? `exit ${code}`}): ${err.trim()}`)
  }
  runChecked('xcrun', ['simctl', 'bootstatus', udid, '-b'])
}

function bootSimulatorSync(udid) {
  const boot = spawnSync('xcrun', ['simctl', 'boot', udid], { encoding: 'utf8', maxBuffer: MAX_BUFFER })
  if (boot.status !== 0 && !/Unable to boot device in current state: Booted/.test(boot.stderr ?? '')) {
    throw new Error(`simctl boot failed: ${(boot.stderr ?? '').trim()}`)
  }
  runChecked('xcrun', ['simctl', 'bootstatus', udid, '-b'])
}

function configureSimulatorKeyboard(udid) {
  // Suppress first-run keyboard tutorial popups and autocorrect interference.
  for (const [domain, key, val] of [
    ['com.apple.Preferences', 'KeyboardDidShowTip', 'true'],
    ['com.apple.keyboard.preferences', 'DidShowContinuousPathIntroduction', 'true'],
    ['com.apple.keyboard.preferences', 'KeyboardAutocorrection', 'false'],
    ['com.apple.keyboard.preferences', 'KeyboardPrediction', 'false'],
  ]) {
    spawnSync('xcrun', ['simctl', 'spawn', udid, 'defaults', 'write', domain, key, '-bool', val], { stdio: 'ignore' })
  }
}

function assertCleanReusedSimulator(udid, memBin, launchdSimPid) {
  const apps = runChecked('xcrun', ['simctl', 'listapps', udid]).stdout
  for (const id of RUNNER_BUNDLES) {
    if (apps.includes(`"${id}"`) || apps.includes(`CFBundleIdentifier = "${id}"`)) {
      throw new Error(
        `Refusing to run on simulator ${udid}: ${id} is already installed there. Uninstall it or omit --udid to use a disposable simulator.`,
      )
    }
  }
  const baseline = checkCleanSimulatorBaseline(memBin, launchdSimPid)
  if (!baseline.clean) {
    throw new Error(
      `Refusing to run on simulator ${udid}: existing App or WebKit processes (${(baseline.pids ?? []).join(', ')}) are already running there.`,
    )
  }
}

/**
 * Copies an unpacked simulator `App.app` into a temp directory with a distinct bundle identifier
 * (`perfmain` or `perfhead`) while keeping the bundle name `App.app` so `sim-mem` matches both
 * builds identically and both can stay installed side-by-side without reinstalling between runs.
 */
function prepareVariantApp(srcApp, destParent, bundleId) {
  mkdirSync(destParent, { recursive: true })
  const destApp = join(destParent, 'App.app')
  runChecked('ditto', [srcApp, destApp])
  runChecked('/usr/libexec/PlistBuddy', ['-c', `Set :CFBundleIdentifier ${bundleId}`, join(destApp, 'Info.plist')])
  runChecked('codesign', ['--force', '--sign', '-', '--deep', destApp])
  return destApp
}

function findLaunchdSimPid(udid) {
  const pgrep = spawnSync('pgrep', ['-x', 'launchd_sim'], { encoding: 'utf8', maxBuffer: MAX_BUFFER })
  const pids = (pgrep.stdout ?? '')
    .trim()
    .split(/\s+/)
    .map(Number)
    .filter((p) => Number.isFinite(p) && p > 1)
  if (!pids.length) throw new Error(`No launchd_sim process running for simulator ${udid}`)

  const ps = runChecked('ps', ['-p', pids.join(','), '-E', '-ww', '-o', 'pid=,command='])
  const matched = []
  for (const line of ps.stdout.split('\n')) {
    const trimmed = line.trim()
    if (!trimmed) continue
    const pid = Number(trimmed.split(/\s+/, 1)[0])
    if (!Number.isFinite(pid) || pid <= 1) continue
    if (trimmed.includes(`SIMULATOR_UDID=${udid}`)) return pid
    matched.push(pid)
  }
  if (matched.length === 1) return matched[0]
  throw new Error(`Could not match launchd_sim PID for simulator ${udid} among [${pids.join(', ')}]`)
}

function compileMemSampler(tempDir) {
  const bin = join(tempDir, 'sim-mem')
  runChecked('cc', ['-O2', '-Wall', '-Wextra', '-o', bin, join(root, 'scripts/ios/sim-mem.c')])
  return bin
}

function checkCleanSimulatorBaseline(memBin, launchdSimPid) {
  const res = spawnSync(memBin, ['--check-clean', String(launchdSimPid)], { encoding: 'utf8', maxBuffer: MAX_BUFFER })
  try {
    return JSON.parse((res.stdout ?? '').trim().split('\n').at(-1) || '{}')
  } catch {
    return { clean: false, pids: [] }
  }
}

/** Terminates Writan app bundles and waits until no App.app or WebKit process remains. */
function resetAppProcesses(udid, memBin, launchdSimPid, bundles = APP_BUNDLES) {
  for (const id of bundles) {
    spawnSync('xcrun', ['simctl', 'terminate', udid, id], { stdio: 'ignore' })
  }
  for (let i = 0; i < 20; i++) {
    const state = checkCleanSimulatorBaseline(memBin, launchdSimPid)
    if (state.clean) return true
    if (i === 10 && Array.isArray(state.pids)) {
      for (const pid of state.pids) {
        try {
          process.kill(pid, 'SIGKILL')
        } catch {}
      }
    }
    sleepMs(250)
  }
  return checkCleanSimulatorBaseline(memBin, launchdSimPid).clean
}

function findXctestrun(derivedData) {
  const products = join(derivedData, 'Build', 'Products')
  if (!existsSync(products)) return null
  const match = readdirSync(products).find((f) => f.endsWith('.xctestrun'))
  return match ? join(products, match) : null
}

function ensurePerfRunner(runnerDir) {
  const existing = findXctestrun(runnerDir)
  if (existing) {
    console.log(`Reusing cached PerfRunner: ${existing}`)
    return existing
  }
  console.log('Building PerfRunner UI test bundle...')
  runChecked(
    'xcodebuild',
    [
      'build-for-testing',
      '-quiet',
      '-project',
      join(root, 'ios/PerfRunner/PerfRunner.xcodeproj'),
      '-scheme',
      'PerfRunner',
      '-configuration',
      'Release',
      '-sdk',
      'iphonesimulator',
      '-destination',
      'generic/platform=iOS Simulator',
      '-derivedDataPath',
      runnerDir,
      'ARCHS=arm64',
      'ONLY_ACTIVE_ARCH=NO',
      'CODE_SIGNING_ALLOWED=NO',
    ],
    { stdio: 'inherit' },
  )
  const built = findXctestrun(runnerDir)
  if (!built) throw new Error(`build-for-testing did not produce an .xctestrun file in ${runnerDir}`)
  return built
}

function sha256File(filePath) {
  return createHash('sha256').update(readFileSync(filePath)).digest('hex')
}

function verifySavedDocx(docxPath, beforeHash, marker) {
  if (!existsSync(docxPath)) return `saved document missing at ${docxPath}`
  const afterHash = sha256File(docxPath)
  if (afterHash === beforeHash) return 'saved document on disk was unchanged after Save'
  const xml = spawnSync('unzip', ['-p', docxPath, 'word/document.xml'], { encoding: 'utf8', maxBuffer: MAX_BUFFER })
  if (xml.status !== 0) return `could not read word/document.xml from saved file (${xml.stderr?.trim() || xml.status})`
  if (!xml.stdout.includes(marker)) return `saved word/document.xml does not contain typed marker "${marker}"`
  return null
}

function installVariantApps(udid, apps, onInstallBundle) {
  const containers = {}
  for (const [bundleId, appPath] of Object.entries(apps)) {
    onInstallBundle?.(bundleId)
    runChecked('xcrun', ['simctl', 'install', udid, appPath])
    containers[bundleId] = runChecked('xcrun', ['simctl', 'get_app_container', udid, bundleId, 'data']).stdout.trim()
  }
  return containers
}

/**
 * Resets an installed app variant's data container and UserDefaults to a fresh cold-launch state
 * without uninstalling/reinstalling the bundle between runs.
 */
function resetAppContainer(udid, bundleId, container, scenario) {
  for (const rel of [
    'Documents',
    'tmp',
    'Library/Caches',
    'Library/WebKit',
    'Library/Saved Application State',
    'Library/HTTPStorages',
    'Library/Cookies',
    'Library/SplashBoard',
  ]) {
    rmSync(join(container, rel), { recursive: true, force: true })
  }
  mkdirSync(join(container, 'tmp'), { recursive: true })
  const docsDir = join(container, 'Documents')
  mkdirSync(docsDir, { recursive: true })

  // Reset UserDefaults through cfprefsd so prior `hasOpenDocuments`/`opened` state never leaks
  // across runs, then write real booleans for `completedSetup` and `mobileAutosave`.
  const del = spawnSync('xcrun', ['simctl', 'spawn', udid, 'defaults', 'delete', bundleId], {
    encoding: 'utf8',
    maxBuffer: MAX_BUFFER,
  })
  if (del.error) throw del.error
  const delText = `${del.stdout ?? ''}\n${del.stderr ?? ''}`
  const escapedId = bundleId.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const missingDomain = new RegExp(`Domain\\s+\\(?${escapedId}\\)?\\s+(not found|does not exist)`, 'i')
  if (del.status !== 0 && !missingDomain.test(delText)) {
    throw new Error(
      `defaults delete ${bundleId} failed (${del.signal ?? `exit ${del.status}`}): ${(del.stderr ?? del.stdout ?? '').trim()}`,
    )
  }
  runChecked('xcrun', ['simctl', 'spawn', udid, 'defaults', 'write', bundleId, 'completedSetup', '-bool', 'true'])
  runChecked('xcrun', ['simctl', 'spawn', udid, 'defaults', 'write', bundleId, 'mobileAutosave', '-bool', 'false'])

  const srcFixture = join(root, 'tests/stress/perf/generated', scenario.file)
  const dstDoc = join(docsDir, scenario.docName)
  copyFileSync(srcFixture, dstDoc)
  return { dstDoc, beforeHash: sha256File(dstDoc) }
}

function ensureSimulatorRunning(simState) {
  let alive = false
  if (simState.launchdSimPid > 1) {
    try {
      process.kill(simState.launchdSimPid, 0)
      alive = true
    } catch {}
  }
  if (!alive) {
    console.log(`Simulator ${simState.udid} is not running; re-booting...`)
    bootSimulatorSync(simState.udid)
    configureSimulatorKeyboard(simState.udid)
    simState.launchdSimPid = findLaunchdSimPid(simState.udid)
  }
  return simState.launchdSimPid
}

function summaryLines(combined) {
  const interesting = combined
    .split('\n')
    .filter((l) => /\[perf\]|error:|failed -|XCT|Assertion/.test(l))
    .slice(-20)
  if (interesting.length) return interesting.join('\n')
  return combined.trim().split('\n').slice(-25).join('\n')
}

async function stopChildGracefully(child, graceMs = 5000) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return
  const closed = once(child, 'close')
  killGroup(child, 'SIGTERM')
  let termTimer
  const termed = await Promise.race([
    closed,
    new Promise((resolve) => (termTimer = setTimeout(() => resolve(null), graceMs))),
  ])
  clearTimeout(termTimer)
  if (!termed) {
    killGroup(child, 'SIGKILL')
    child.stdout?.destroy()
    child.stderr?.destroy()
    let killTimer
    await Promise.race([
      closed,
      new Promise((resolve) => (killTimer = setTimeout(() => resolve(null), 5000))),
    ])
    clearTimeout(killTimer)
  }
}

async function stopSampler(sampler, activeChildren) {
  if (!sampler) return
  if (sampler.exitCode === null && sampler.signalCode === null) {
    const samplerClosed = once(sampler, 'close')
    try {
      sampler.kill('SIGTERM')
    } catch {}
    let memTimer
    const memDone = await Promise.race([
      samplerClosed,
      new Promise((resolve) => (memTimer = setTimeout(() => resolve(null), 5000))),
    ])
    clearTimeout(memTimer)
    if (!memDone) {
      try {
        sampler.kill('SIGKILL')
      } catch {}
    }
  }
  activeChildren.delete(sampler)
}

/**
 * Manages a single persistent `xcodebuild test-without-building` XCUITest session controlled over
 * loopback HTTP so `xcodebuild` starts once per comparison instead of once per run.
 */
async function createPerfSession({ udid, xctestrun, testIdentifier, activeChildren, onInstallBundle }) {
  const token = randomBytes(16).toString('hex')
  let waitingNextRes = null
  let activeRun = null
  let closing = false
  let sessionChild = null
  let sessionOut = ''
  let sessionErr = ''
  let lastSpawnError = null
  let lastExitProblem = null

  const deliverTo = (res) => {
    if (closing) {
      res.writeHead(200, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify({ done: true }))
      return
    }
    if (activeRun && !activeRun.delivered) {
      activeRun.delivered = true
      try {
        activeRun.onDeliver?.()
      } catch (err) {
        res.writeHead(500, { 'Content-Type': 'application/json' })
        res.end(JSON.stringify({ error: String(err) }))
        const run = activeRun
        activeRun = null
        run.reject(err)
        return
      }
      res.writeHead(200, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify(activeRun.job))
      return
    }
    waitingNextRes = res
    res.on('close', () => {
      if (waitingNextRes === res) waitingNextRes = null
    })
  }

  const server = createServer((req, res) => {
    if (req.headers['x-perf-token'] !== token) {
      res.writeHead(403, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify({ error: 'forbidden' }))
      return
    }
    if (req.method === 'GET' && req.url === '/next') {
      deliverTo(res)
      return
    }
    if (req.method === 'POST' && req.url === '/result') {
      const chunks = []
      let size = 0
      req.on('data', (chunk) => {
        size += chunk.length
        if (size <= MAX_BODY_BYTES) chunks.push(chunk)
      })
      req.on('end', () => {
        if (size > MAX_BODY_BYTES) {
          res.writeHead(413, { 'Content-Type': 'application/json' })
          res.end(JSON.stringify({ error: 'payload too large' }))
          return
        }
        let parsed
        try {
          parsed = JSON.parse(Buffer.concat(chunks).toString('utf8'))
        } catch {
          res.writeHead(400, { 'Content-Type': 'application/json' })
          res.end(JSON.stringify({ error: 'invalid json' }))
          return
        }
        if (!activeRun || !activeRun.delivered) {
          res.writeHead(409, { 'Content-Type': 'application/json' })
          res.end(JSON.stringify({ error: 'no active run' }))
          return
        }
        res.writeHead(200, { 'Content-Type': 'application/json' })
        res.end(JSON.stringify({ ok: true }))
        const run = activeRun
        activeRun = null
        run.resolve(parsed)
      })
      return
    }
    res.writeHead(404, { 'Content-Type': 'application/json' })
    res.end(JSON.stringify({ error: 'not found' }))
  })

  await new Promise((resolveListen, rejectListen) => {
    server.once('error', rejectListen)
    server.listen(0, '127.0.0.1', resolveListen)
  })
  const { port } = server.address()
  const baseUrl = `http://127.0.0.1:${port}`

  const isAlive = () => Boolean(sessionChild && sessionChild.exitCode === null && sessionChild.signalCode === null)

  const ensureStarted = () => {
    if (isAlive()) return false
    sessionOut = ''
    sessionErr = ''
    lastSpawnError = null
    lastExitProblem = null
    const env = {
      ...process.env,
      TEST_RUNNER_WRITAN_PERF_URL: baseUrl,
      TEST_RUNNER_WRITAN_PERF_TOKEN: token,
    }
    const child = spawn(
      'xcodebuild',
      [
        'test-without-building',
        '-xctestrun',
        xctestrun,
        '-destination',
        `platform=iOS Simulator,arch=arm64,id=${udid}`,
        '-enableCodeCoverage',
        'NO',
        '-parallel-testing-enabled',
        'NO',
        `-only-testing:${testIdentifier}`,
      ],
      { cwd: root, env, stdio: ['ignore', 'pipe', 'pipe'], detached: true },
    )
    child.group = true
    sessionChild = child
    activeChildren.add(child)
    child.once('spawn', () => {
      if (sessionChild !== child) return
      for (const id of ['com.eliroizman.writan.perfhost', 'com.eliroizman.writan.perfrunner.xctrunner']) {
        onInstallBundle?.(id)
      }
    })
    child.stdout.on('data', (c) => {
      if (sessionChild === child) sessionOut = (sessionOut + c).slice(-128_000)
    })
    child.stderr.on('data', (c) => {
      if (sessionChild === child) sessionErr = (sessionErr + c).slice(-128_000)
    })
    child.on('error', (spawnErr) => {
      activeChildren.delete(child)
      if (sessionChild === child) {
        sessionChild = null
        lastSpawnError = spawnErr
        lastExitProblem = `xcodebuild failed to spawn: ${spawnErr.message}`
      }
      if (activeRun && activeRun.ownerChild === child) {
        const run = activeRun
        activeRun = null
        run.reject(new Error(`xcodebuild failed to spawn: ${spawnErr.message}`))
      }
    })
    child.on('close', (code, signal) => {
      activeChildren.delete(child)
      if (sessionChild !== child) return
      sessionChild = null
      const detail = summaryLines(`${sessionOut}\n${sessionErr}`)
      if (code !== 0 || signal) {
        lastExitProblem = `xcodebuild session exited with ${signal ?? `exit ${code}`}${detail ? `: ${detail}` : ''}`
      } else if (!closing) {
        lastExitProblem = `xcodebuild session exited unexpectedly before shutdown${detail ? `: ${detail}` : ''}`
      }
      if (activeRun && activeRun.ownerChild === child) {
        const run = activeRun
        activeRun = null
        run.reject(new Error(`xcodebuild exited unexpectedly (${signal ?? `exit ${code}`}): ${detail}`))
      }
    })
    return true
  }

  const killSession = async () => {
    const child = sessionChild
    sessionChild = null
    if (waitingNextRes) {
      try {
        waitingNextRes.destroy()
      } catch {}
      waitingNextRes = null
    }
    if (child) {
      await stopChildGracefully(child)
      activeChildren.delete(child)
    }
  }

  const runJob = async (job, { onDeliver }) => {
    const freshSession = ensureStarted()
    const ownerChild = sessionChild
    if (!ownerChild) {
      return { error: `xcodebuild failed to start${lastSpawnError ? `: ${lastSpawnError.message}` : ''}` }
    }
    const timeoutMs = freshSession ? SESSION_START_TIMEOUT_MS : RUN_TIMEOUT_MS
    let timer
    try {
      const result = await new Promise((resolveRun, rejectRun) => {
        activeRun = { job, onDeliver, delivered: false, ownerChild, resolve: resolveRun, reject: rejectRun }
        timer = setTimeout(() => {
          if (activeRun && activeRun.ownerChild === ownerChild) {
            const detail = summaryLines(`${sessionOut}\n${sessionErr}`)
            activeRun = null
            rejectRun(
              Object.assign(new Error(`timed out after ${timeoutMs / 1000} s${detail ? `: ${detail}` : ''}`), {
                timedOut: true,
              }),
            )
          }
        }, timeoutMs)
        if (waitingNextRes) {
          const res = waitingNextRes
          waitingNextRes = null
          deliverTo(res)
        }
      })
      return { result }
    } catch (err) {
      if (activeRun?.ownerChild === ownerChild) activeRun = null
      if (sessionChild === ownerChild) await killSession()
      return { error: err.message }
    } finally {
      clearTimeout(timer)
    }
  }

  const close = async () => {
    closing = true
    let closeProblem = null
    if (waitingNextRes) {
      const res = waitingNextRes
      waitingNextRes = null
      deliverTo(res)
    }
    if (isAlive()) {
      const child = sessionChild
      const closed = once(child, 'close')
      let closeTimer
      const exited = await Promise.race([
        closed,
        new Promise((resolveWait) => (closeTimer = setTimeout(() => resolveWait(null), 15_000))),
      ])
      clearTimeout(closeTimer)
      if (!exited) {
        await killSession()
        closeProblem = 'xcodebuild session did not exit cleanly within 15 s after finishing runs'
      } else {
        const [code, signal] = exited
        if (code !== 0 || signal) {
          const detail = summaryLines(`${sessionOut}\n${sessionErr}`)
          closeProblem = `xcodebuild session exited with ${signal ?? `exit ${code}`}${detail ? `: ${detail}` : ''}`
        }
      }
    } else if (lastExitProblem) {
      closeProblem = lastExitProblem
    }
    server.close()
    return closeProblem
  }

  return { runJob, close }
}

async function runSingleMeasurement({
  simState,
  memBin,
  session,
  bundleId,
  container,
  scenario,
  label,
  activeChildren,
  outlived,
}) {
  const { udid } = simState
  const launchdSimPid = ensureSimulatorRunning(simState)
  if (!resetAppProcesses(udid, memBin, launchdSimPid)) {
    outlived.push(`${label}-pre`)
    return { problem: 'simulator still had live App or WebKit processes before run' }
  }

  const { dstDoc, beforeHash } = resetAppContainer(udid, bundleId, container, scenario)

  let sampler = null
  let samplerOut = ''
  let samplerErr = null
  const startSampler = () => {
    sampler = spawn(memBin, [String(launchdSimPid), '100'], { stdio: ['ignore', 'pipe', 'pipe'] })
    sampler.stdout.on('data', (c) => (samplerOut += c))
    sampler.on('error', (err) => {
      samplerErr = err
      activeChildren.delete(sampler)
    })
    activeChildren.add(sampler)
  }

  const { result, error } = await session.runJob(
    {
      bundleId,
      docTitle: scenario.docTitle,
      firstToken: scenario.firstToken,
      marker: scenario.marker,
      label,
    },
    { onDeliver: startSampler },
  )

  await stopSampler(sampler, activeChildren)
  const cleaned = resetAppProcesses(udid, memBin, launchdSimPid, error ? RUNNER_BUNDLES : APP_BUNDLES)
  if (!cleaned) outlived.push(label)

  const fail = (problem) => {
    console.log(`  [${label}] FAILED: ${problem}`)
    return { problem }
  }

  if (error) return fail(error)
  if (samplerErr) return fail(`memory sampler failed to spawn: ${samplerErr.message}`)
  if (!result?.ok) return fail(result?.error || 'XCTest run reported failure without details')
  const timings = result.timings
  if (!timings || typeof timings !== 'object') return fail('XCTest run did not return timings')

  let mem = null
  const memLine = samplerOut.trim().split('\n').at(-1)
  if (memLine) {
    try {
      mem = JSON.parse(memLine)
    } catch {}
  }
  if (!mem?.seenApp || !mem?.seenWeb || !(mem.peakMb > 0) || !(mem.webPeakMb > 0)) {
    return fail(`memory sampler did not observe both app and WebKit processes (${memLine || 'no output'})`)
  }

  const saveProblem = verifySavedDocx(dstDoc, beforeHash, scenario.marker)
  if (saveProblem) return fail(saveProblem)

  const json = {
    ...timings,
    peakMb: mem.peakMb,
    appPeakMb: mem.appPeakMb,
    webPeakMb: mem.webPeakMb,
  }
  console.log(
    `  [${label}] launch=${json.launchMs}ms open=${json.openMs}ms typing=${json.typingMs}ms scroll=${json.scrollMs}ms save=${json.saveMs}ms peak=${json.peakMb}MB (app=${json.appPeakMb}MB web=${json.webPeakMb}MB)`,
  )
  return { json }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.platform !== 'darwin') {
    throw new Error('scripts/perf-compare-ios.mjs must run on macOS with Xcode and iOS Simulator')
  }
  const { udid: explicitUdid, runnerDir: explicitRunnerDir, mainApp, headApp } = parseArgs(process.argv.slice(2))
  const tempDir = mkdtempSync(join(tmpdir(), 'writan-ios-perf-'))
  const runnerDir = explicitRunnerDir || join(tempDir, 'perf-runner')
  const activeChildren = new Set()
  const outlived = []
  let sim = null
  let session = null
  const installedBundles = new Set()

  const cleanup = () => {
    for (const child of activeChildren) killGroup(child, 'SIGKILL')
    activeChildren.clear()
    if (sim?.disposable && sim.udid) {
      spawnSync('xcrun', ['simctl', 'shutdown', sim.udid], { stdio: 'ignore' })
      spawnSync('xcrun', ['simctl', 'delete', sim.udid], { stdio: 'ignore' })
      sim = null
    } else if (installedBundles.size > 0 && sim?.udid) {
      let rebooted = false
      for (const id of [...installedBundles]) {
        spawnSync('xcrun', ['simctl', 'terminate', sim.udid, id], { stdio: 'ignore' })
        let res = spawnSync('xcrun', ['simctl', 'uninstall', sim.udid, id], {
          encoding: 'utf8',
          maxBuffer: MAX_BUFFER,
        })
        if (res.status !== 0 && !rebooted && /Shutdown/i.test(res.stderr ?? '')) {
          rebooted = true
          try {
            bootSimulatorSync(sim.udid)
            res = spawnSync('xcrun', ['simctl', 'uninstall', sim.udid, id], {
              encoding: 'utf8',
              maxBuffer: MAX_BUFFER,
            })
          } catch (e) {
            console.warn(`Warning: could not reboot simulator ${sim.udid} to uninstall ${id}: ${e.message}`)
            continue
          }
        }
        if (res.status === 0 || /not installed|No such file/i.test(res.stderr ?? '')) {
          installedBundles.delete(id)
        } else {
          console.warn(
            `Warning: could not uninstall ${id} from reused simulator ${sim.udid}: ${(res.stderr ?? '').trim() || `exit ${res.status}`}`,
          )
        }
      }
    }
  }
  for (const sig of ['SIGINT', 'SIGTERM']) {
    process.on(sig, () => {
      cleanup()
      process.exit(128 + (sig === 'SIGINT' ? 2 : 15))
    })
  }

  try {
    sim = prepareSimulator(explicitUdid)
    // Start simulator boot immediately so fixture generation, mem sampler compilation, variant
    // signing, and any cold PerfRunner build overlap with boot time.
    const bootHandle = startBootSimulator(sim.udid, activeChildren)
    runChecked('python3', ['tests/stress/perf/generate.py'], { stdio: 'inherit' })
    const memBin = compileMemSampler(tempDir)
    const mainVariantApp = prepareVariantApp(mainApp, join(tempDir, 'main-app'), MAIN_BUNDLE_ID)
    const headVariantApp = prepareVariantApp(headApp, join(tempDir, 'head-app'), HEAD_BUNDLE_ID)
    const xctestrun = ensurePerfRunner(runnerDir)

    await finishBootSimulator(sim.udid, bootHandle)
    const simState = { udid: sim.udid, launchdSimPid: findLaunchdSimPid(sim.udid) }
    if (!sim.disposable) assertCleanReusedSimulator(sim.udid, memBin, simState.launchdSimPid)
    configureSimulatorKeyboard(sim.udid)

    const trackInstalled = (bundleId) => {
      if (!sim.disposable) installedBundles.add(bundleId)
    }
    const containers = installVariantApps(
      sim.udid,
      { [MAIN_BUNDLE_ID]: mainVariantApp, [HEAD_BUNDLE_ID]: headVariantApp },
      trackInstalled,
    )

    session = await createPerfSession({
      udid: sim.udid,
      xctestrun,
      testIdentifier: SCENARIOS[0].test,
      activeChildren,
      onInstallBundle: trackInstalled,
    })

    const results = createResults(SCENARIOS)
    const { warmUp } = await runPairedScenarios({
      results,
      firstPairs: FIRST_PAIRS,
      morePairs: MORE_PAIRS,
      allowed: ALLOWED_HEAD_FAILURES,
      trackWarmUpFailure: true,
      measureRun: (scenario, isHead, { warmUp: isWarmUp }) => {
        const bundleId = isHead ? HEAD_BUNDLE_ID : MAIN_BUNDLE_ID
        return runSingleMeasurement({
          simState,
          memBin,
          session,
          bundleId,
          container: containers[bundleId],
          scenario,
          label: `${isWarmUp ? 'warm-' : ''}${isHead ? 'this' : 'main'}`,
          activeChildren,
          outlived,
        })
      },
    })

    const closeProblem = await session.close()
    session = null

    const extraFailures = []
    if (closeProblem) extraFailures.push(closeProblem)
    if (outlived.length) {
      extraFailures.push(`processes of ${outlived.length} runs were still there after cleanup (${outlived.join(', ')})`)
    }
    const { report, ok } = formatReport({
      heading: 'Performance against main, iOS Simulator on macOS',
      results,
      allowed: ALLOWED_HEAD_FAILURES,
      note: 'peakMb is the peak physical memory footprint (ri_phys_footprint) of the app and its WebKit processes, sampled every 100 ms.',
      warmUp,
      extraFailures,
    })
    console.log(report)
    if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, report)
    process.exitCode = ok ? 0 : 1
  } finally {
    if (session) await session.close().catch(() => {})
    cleanup()
    rmSync(tempDir, { recursive: true, force: true })
  }
}
