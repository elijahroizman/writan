// Packaged Tauri desktop startup + native 64-bit Rust batch benchmark runner.
// Kept out of regular PR CI so PR checks stay fast; run locally via:
//   node scripts/perf-desktop.mjs [--runs=3] [--build] [--compare-wasm] [--summary] [--out=desktop.json]
//   node scripts/perf.mjs --desktop ...
import { spawn, spawnSync } from 'node:child_process'
import { once } from 'node:events'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const args = process.argv.slice(2)
const runs = Math.max(1, Number(args.find((a) => a.startsWith('--runs='))?.slice(7)) || 3)
const shouldBuild = args.includes('--build')
const skipNative = args.includes('--skip-native')
const skipLaunch = args.includes('--skip-launch')
const compareWasm = args.includes('--compare-wasm')
const showSummary = args.includes('--summary')
const outArg = args.find((a) => a.startsWith('--out='))?.slice(6)
const wasmJsonArg = args.find((a) => a.startsWith('--wasm-json='))?.slice(12)
const binArg = args.find((a) => a.startsWith('--bin='))?.slice(6)

if (shouldBuild && binArg) {
  throw new Error('Cannot combine --build with --bin=<path>. Pass --build to build and launch target/release/writan, or --bin=<path> to benchmark an existing binary.')
}

function cargoTargetDir(manifestDir) {
  return process.env.CARGO_TARGET_DIR ? resolve(process.env.CARGO_TARGET_DIR) : resolve(manifestDir, 'target')
}

function builtBinaryPath() {
  const dir = cargoTargetDir(resolve(root, 'src-tauri'))
  return resolve(dir, 'release', process.platform === 'win32' ? 'writan.exe' : 'writan')
}

function defaultBinaryPath() {
  if (process.platform === 'darwin') {
    const dir = cargoTargetDir(resolve(root, 'src-tauri'))
    const bundle = resolve(dir, 'release/bundle/macos/Writan.app/Contents/MacOS/writan')
    if (existsSync(bundle)) return bundle
  }
  return builtBinaryPath()
}

function commandExists(name) {
  const probe = spawnSync(process.platform === 'win32' ? 'where' : 'which', [name], { stdio: 'ignore' })
  return !probe.error && probe.status === 0
}

function runChecked(cmd, cmdArgs, opts = {}) {
  const useCmdShell = process.platform === 'win32' && /\.(cmd|bat)$/i.test(cmd)
  const res = useCmdShell
    ? spawnSync(
        process.env.ComSpec ?? 'cmd.exe',
        ['/d', '/s', '/c', `"${[cmd, ...cmdArgs].map((a) => `"${String(a).replaceAll('"', '""')}"`).join(' ')}"`],
        { cwd: root, stdio: 'inherit', windowsVerbatimArguments: true, ...opts },
      )
    : spawnSync(cmd, cmdArgs, { cwd: root, stdio: 'inherit', ...opts })
  if (res.error) throw res.error
  if (res.status !== 0) {
    throw new Error(`${cmd} ${cmdArgs.join(' ')} failed (status=${res.status}, signal=${res.signal})`)
  }
  return res
}

function cargoBuildExecutable(buildArgs, binName) {
  const res = runChecked('cargo', ['build', '--message-format=json-render-diagnostics', ...buildArgs], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  let executable = null
  for (const line of res.stdout.split(/\r?\n/)) {
    if (!line.startsWith('{')) continue
    try {
      const msg = JSON.parse(line)
      if (msg.reason === 'compiler-artifact' && msg.executable && msg.target?.name === binName) {
        executable = msg.executable
      }
    } catch {}
  }
  if (!executable) {
    throw new Error(`cargo build did not report an executable for binary "${binName}"`)
  }
  return executable
}

function npmCmd() {
  return process.platform === 'win32' ? 'npm.cmd' : 'npm'
}

function median(values) {
  if (!values.length) return null
  const s = [...values].sort((a, b) => a - b)
  return s[Math.floor(s.length / 2)]
}

function round1(n) {
  return typeof n === 'number' && Number.isFinite(n) ? Math.round(n * 10) / 10 : null
}

function isolatedEnv(runHome, outFile, useXvfb) {
  const env = { ...process.env, WRITAN_PERF_STARTUP_FILE: outFile }
  if (process.platform === 'linux') {
    env.XDG_CONFIG_HOME = join(runHome, 'config')
    env.XDG_DATA_HOME = join(runHome, 'data')
    env.XDG_CACHE_HOME = join(runHome, 'cache')
    mkdirSync(env.XDG_CONFIG_HOME, { recursive: true })
    mkdirSync(env.XDG_DATA_HOME, { recursive: true })
    mkdirSync(env.XDG_CACHE_HOME, { recursive: true })
    if (useXvfb) {
      env.WEBKIT_DISABLE_COMPOSITING_MODE = process.env.WEBKIT_DISABLE_COMPOSITING_MODE ?? '1'
      env.LIBGL_ALWAYS_SOFTWARE = process.env.LIBGL_ALWAYS_SOFTWARE ?? '1'
    }
  } else if (process.platform === 'darwin') {
    env.HOME = runHome
    mkdirSync(join(runHome, 'Library', 'Application Support'), { recursive: true })
    mkdirSync(join(runHome, 'Library', 'Caches'), { recursive: true })
    mkdirSync(join(runHome, 'Library', 'Preferences'), { recursive: true })
  } else if (process.platform === 'win32') {
    env.APPDATA = join(runHome, 'AppData', 'Roaming')
    env.LOCALAPPDATA = join(runHome, 'AppData', 'Local')
    env.WEBVIEW2_USER_DATA_FOLDER = join(runHome, 'WebView2')
    mkdirSync(env.APPDATA, { recursive: true })
    mkdirSync(env.LOCALAPPDATA, { recursive: true })
    mkdirSync(env.WEBVIEW2_USER_DATA_FOLDER, { recursive: true })
  }
  return env
}

// 1. Generate deterministic corpus
runChecked('python3', ['tests/stress/perf/generate.py'])

// 2. Native Rust batch benchmarks (tests/stress/harness/src/bin/perf-native.rs)
let native = null
if (!skipNative) {
  const harnessDir = resolve(root, 'tests/stress/harness')
  const manifest = resolve(harnessDir, 'Cargo.toml')
  const nativeBin = cargoBuildExecutable(
    ['--release', '--manifest-path', manifest, '--bin', 'perf-native'],
    'perf-native',
  )
  const run = runChecked(nativeBin, [resolve(root, 'tests/stress/perf/generated')], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  native = JSON.parse(run.stdout)
}

// 3. Packaged Tauri desktop cold-start-to-shell-mount timing
let desktopLaunch = null
if (!skipLaunch) {
  let binPath = binArg ? resolve(binArg) : defaultBinaryPath()
  if (shouldBuild) {
    // Always rebuild production frontend assets and the release desktop binary, then launch the
    // exact executable Cargo reports (honoring CARGO_TARGET_DIR and CARGO_BUILD_TARGET).
    runChecked(npmCmd(), ['run', 'build'])
    binPath = cargoBuildExecutable(
      ['--release', '--features', 'tauri/custom-protocol', '--manifest-path', resolve(root, 'src-tauri/Cargo.toml'), '--bin', 'writan'],
      'writan',
    )
  }

  if (!existsSync(binPath)) {
    desktopLaunch = {
      skipped: true,
      reason: `Packaged binary not found at ${binPath}. Pass --build or --bin=<path> to measure desktop startup.`,
    }
  } else {
    const headlessLinux = process.platform === 'linux' && !process.env.DISPLAY && !process.env.WAYLAND_DISPLAY
    const useXvfb = headlessLinux && commandExists('xvfb-run')
    if (headlessLinux && !useXvfb) {
      desktopLaunch = {
        skipped: true,
        reason: 'Headless Linux detected without DISPLAY/WAYLAND_DISPLAY or xvfb-run.',
      }
    } else {
      const samples = []
      const tempRoot = mkdtempSync(join(tmpdir(), 'writan-desktop-perf-'))
      try {
        for (let i = 0; i < runs; i++) {
          const outFile = join(tempRoot, `startup-${i}.json`)
          const runHome = join(tempRoot, `profile-${i}`)
          mkdirSync(runHome, { recursive: true })
          const env = isolatedEnv(runHome, outFile, useXvfb)
          const useDbus = useXvfb && commandExists('dbus-run-session')
          if (useDbus) delete env.DBUS_SESSION_BUS_ADDRESS
          const cmd = useXvfb ? 'xvfb-run' : binPath
          const cmdArgs = useXvfb ? (useDbus ? ['-a', 'dbus-run-session', '--', binPath] : ['-a', binPath]) : []
          const t0 = performance.now()
          const child = spawn(cmd, cmdArgs, {
            cwd: root,
            env,
            detached: process.platform !== 'win32',
            stdio: ['ignore', 'pipe', 'pipe'],
          })
          let stderr = ''
          child.stderr.on('data', (chunk) => (stderr += chunk))
          let timedOut = false
          const timer = setTimeout(() => {
            timedOut = true
            try {
              if (process.platform !== 'win32' && child.pid) process.kill(-child.pid, 'SIGKILL')
              else child.kill('SIGKILL')
            } catch {}
          }, 30_000)
          const [status, signal] = await once(child, 'exit')
          clearTimeout(timer)
          const wallMs = round1(performance.now() - t0)
          if (!existsSync(outFile)) {
            throw new Error(
              `Desktop launch run ${i + 1} did not write startup report (timedOut=${timedOut}, status=${status}, signal=${signal}): ${stderr.trim().slice(0, 400)}`,
            )
          }
          const data = JSON.parse(readFileSync(outFile, 'utf8'))
          samples.push({
            run: i + 1,
            processToShellMountMs: data.processToShellMountMs,
            webMs: data.webMs,
            wallMs,
            rssMb: data.rssKb != null ? round1(data.rssKb / 1024) : null,
          })
        }
      } finally {
        rmSync(tempRoot, { recursive: true, force: true })
      }
      const pti = samples.map((s) => s.processToShellMountMs)
      const rssValues = samples.map((s) => s.rssMb).filter((v) => v != null)
      desktopLaunch = {
        binary: binPath,
        headlessXvfb: useXvfb,
        runs: samples.length,
        medianProcessToShellMountMs: round1(median(pti)),
        minProcessToShellMountMs: round1(Math.min(...pti)),
        maxProcessToShellMountMs: round1(Math.max(...pti)),
        medianRssMb: rssValues.length ? round1(median(rssValues)) : null,
        samples,
      }
    }
  }
}

// 4. Optional WASM comparison (either from saved JSON or fresh perf run)
let wasmComparison = null
if (wasmJsonArg || compareWasm) {
  let wasmSuites = null
  if (wasmJsonArg) {
    const parsed = JSON.parse(readFileSync(resolve(wasmJsonArg), 'utf8'))
    wasmSuites = parsed.suites ?? parsed
  } else {
    // Fresh browser perf suites require current VITE_TEST_HOOKS=1 assets. Always rebuild them
    // before running the comparison so a stale or non-hook dist/ never breaks the suites.
    runChecked(npmCmd(), ['run', 'build'], {
      env: { ...process.env, VITE_TEST_HOOKS: '1' },
    })
    const tmpOut = join(tmpdir(), `writan-wasm-compare-${process.pid}.json`)
    try {
      runChecked(process.execPath, ['scripts/perf.mjs', '--suite=convert,pdf-export', `--out=${tmpOut}`])
      wasmSuites = JSON.parse(readFileSync(tmpOut, 'utf8')).suites
    } finally {
      rmSync(tmpOut, { force: true })
    }
  }
  const conv = wasmSuites.find((s) => s.type === 'convert')
  const pdfExp = wasmSuites.find((s) => s.type === 'pdf-export')
  if (native && (conv || pdfExp)) {
    const row = (name, wasmMs, nativeMs) => ({
      workload: name,
      wasmMs: round1(wasmMs),
      nativeMs: round1(nativeMs),
      speedup: wasmMs && nativeMs ? `${(wasmMs / nativeMs).toFixed(2)}x` : null,
    })
    wasmComparison = [
      conv ? row('docx -> md', conv.docxToMd?.ms, native.docxToMd?.ms) : null,
      conv ? row('xlsx -> md', conv.xlsxToMd?.ms, native.xlsxToMd?.ms) : null,
      conv ? row('md -> docx', conv.mdToDocx?.ms, native.mdToDocx?.ms) : null,
      pdfExp ? row('images -> pdf (12 PNGs)', pdfExp.imagesBatch12?.ms, native.imagesBatch12Pdf?.ms) : null,
    ].filter(Boolean)
  }
}

const report = {
  platform: process.platform,
  arch: process.arch,
  timestamp: new Date().toISOString(),
  desktopLaunch,
  native,
  wasmComparison,
}

console.log(JSON.stringify(report, null, 2))
if (outArg) {
  writeFileSync(resolve(outArg), JSON.stringify(report, null, 2) + '\n')
}
if (showSummary) {
  if (desktopLaunch && !desktopLaunch.skipped) {
    console.log(
      `\nDesktop cold start to shell mount (${desktopLaunch.runs} runs): median ${desktopLaunch.medianProcessToShellMountMs} ms (min ${desktopLaunch.minProcessToShellMountMs} ms, max ${desktopLaunch.maxProcessToShellMountMs} ms), RSS ${desktopLaunch.medianRssMb ?? '—'} MB`,
    )
  }
  if (wasmComparison?.length) {
    console.log('\n| Workload | WASM Worker (ms) | Native Rust (ms) | Speedup |')
    console.log('| --- | ---: | ---: | ---: |')
    for (const r of wasmComparison) {
      console.log(`| ${r.workload} | ${r.wasmMs} | ${r.nativeMs} | ${r.speedup} |`)
    }
  }
}
