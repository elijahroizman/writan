// Builds the document and PDF engines for WebAssembly: one module for each Office format's editor
// (Word, PowerPoint, Excel and CSV), so opening a document loads only its own format's code, one
// for the conversion worker, which reads and writes them all, and the PDF and legacy PowerPoint
// modules. Each loads on demand. The wasm-bindgen CLI version must match the pin in
// crates/Cargo.toml.
//
// With --web, also builds crates/collab-wasm, the iroh client the web build joins shared documents
// with (docs/internals/web.md). Its crypto library has C code, so that needs a C compiler that
// targets WebAssembly: clang on Linux, or Homebrew's llvm on a Mac
// (CC_wasm32_unknown_unknown=$(brew --prefix llvm)/bin/clang).

import { spawn } from 'node:child_process'
import { existsSync, readdirSync, rmSync, statSync } from 'node:fs'
import { delimiter, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const script = fileURLToPath(import.meta.url)
const root = join(dirname(script), '..')
const crates = join(root, 'crates')
const env = { ...process.env, CARGO_TARGET_DIR: resolve(crates, process.env.CARGO_TARGET_DIR ?? 'target') }
const shared = Math.max(...[script, join(crates, 'Cargo.toml'), join(crates, 'Cargo.lock')].map(path => statSync(path).mtimeMs))

function newest(path) {
  const info = statSync(path)
  if (!info.isDirectory()) return info.mtimeMs
  return Math.max(info.mtimeMs, ...readdirSync(path).filter(name => name !== 'target' && !name.startsWith('.'))
    .map(name => newest(join(path, name))))
}

/** What to build: the package, where its bindings go, the crates it's made of, wasm-bindgen's flags. */
function stale(pkg, output, sources, flags = [], cwd = crates, target = env.CARGO_TARGET_DIR, always = false) {
  const name = pkg.replaceAll('-', '_')
  const out = join(root, output)
  const built = [name + '_bg.wasm', name + '.js', name + '.d.ts'].map(file => join(out, file))
  const changed = Math.max(shared, ...sources.map(source => newest(join(crates, source))))
  if (!always && !process.argv.includes('--force') && built.every(file => existsSync(file) && statSync(file).mtimeMs >= changed)) return []
  return [{ pkg, name, output, out, flags, cwd, target }]
}

const run = (cmd, args, opts) =>
  new Promise((resolve, reject) => {
    const child = spawn(cmd, args, { stdio: 'inherit', ...opts })
    child.on('error', reject)
    // A child killed by a signal exits with no code: that's a failure too.
    child.on('exit', (code, signal) => (code === 0 ? resolve() : reject(new Error(`${cmd} ${args.join(' ')} ${signal ? `was killed by ${signal}` : `exited with ${code}`}`))))
  })

/**
 * Builds a workspace's stale packages with one cargo run, so they compile side by side and share
 * their dependencies, then writes each one's bindings.
 */
async function build(jobs) {
  if (!jobs.length) return
  const { cwd, target } = jobs[0]
  await run('cargo', ['build', '--release', '--target', 'wasm32-unknown-unknown', ...jobs.flatMap(j => ['-p', j.pkg])], { cwd, env: { ...env, CARGO_TARGET_DIR: target } })
  await Promise.all(jobs.map(async ({ name, out, output, flags, pkg }) => {
    const wasm = join(target, 'wasm32-unknown-unknown', 'release', name + '.wasm')
    // Strip debugger-only function names to reduce the amount of code the app loads.
    await run('wasm-bindgen', ['--target', 'web', '--remove-name-section', ...flags, '--out-dir', out, wasm])
    console.log(`Built ${pkg} into ${output}`)
  }))
}

/** The newest of `names` on the PATH (`llvm-ar`, else `llvm-ar-18`, `llvm-ar-17`…), or null. */
function onPath(name) {
  for (const dir of (process.env.PATH ?? '').split(delimiter)) {
    if (!existsSync(dir)) continue
    const found = readdirSync(dir).filter(f => f === name || new RegExp(`^${name}-\\d+$`).test(f))
      .sort((a, b) => (Number(b.split('-').pop()) || 1e9) - (Number(a.split('-').pop()) || 1e9))
    if (found.length) return join(dir, found[0])
  }
  return null
}

// What each Office module is made of: the shared crates, and its format's. office-word draws
// SmartArt diagrams with office-slides' code, so the Word module is built from it too.
const sharedCrates = ['office-core', 'office-engine', 'office-wasm']
const word = ['office-slides', 'office-word', 'office-word-wasm']
const slides = ['office-slides', 'office-slides-wasm']
const sheets = ['office-sheets', 'office-sheets-wasm']
const convert = ['office-sheets', 'office-slides', 'office-word', 'office-convert-wasm']
// The reset function lets src/engine/load.ts drop an editor's module's memory once no document of
// its format uses it, and start a fresh instance from the compiled code. The conversion worker
// is ended instead (src/lib/workerRpc.ts), so its module doesn't need one.
const reset = ['--experimental-reset-state-function']
const modules = [
  ['office-word-wasm', 'src/engine/wasm', [...sharedCrates, ...word], reset],
  ['office-slides-wasm', 'src/engine/wasm', [...sharedCrates, ...slides], reset],
  ['office-sheets-wasm', 'src/engine/wasm', [...sharedCrates, ...sheets], reset],
  ['office-convert-wasm', 'src/engine/wasm', [...sharedCrates, ...convert], []],
  ['office-pdf-wasm', 'src/lib/pdf/wasm', ['office-pdf', 'office-pdf-wasm'], []],
  ['office-ppt-wasm', 'src/engine/ppt/wasm', ['office-ppt-wasm'], []],
]
const stales = modules.flatMap(([pkg, output, sources, flags]) => stale(pkg, output, sources, flags))
// All or none: built together, their shared dependencies get the same features (a PDF-only
// build would pick another compressor), so the output never depends on which one changed.
const engines = stales.length ? modules.flatMap(([pkg, output, , flags]) => stale(pkg, output, [], flags, crates, env.CARGO_TARGET_DIR, true)) : []

let web = []
if (process.argv.includes('--web')) {
  // Unless set already: clang, and LLVM's ar, which knows WebAssembly objects.
  env.CC_wasm32_unknown_unknown ??= 'clang'
  env.AR_wasm32_unknown_unknown ??= onPath('llvm-ar') ?? 'llvm-ar'
  // Its own workspace, with its own lock file (crates/collab-wasm/Cargo.toml).
  // Its own target directory (unless CARGO_TARGET_DIR says otherwise), so it builds while the
  // engines do instead of waiting for their lock, and CI's cache of that workspace holds it.
  const target = process.env.CARGO_TARGET_DIR ? env.CARGO_TARGET_DIR : join(crates, 'collab-wasm', 'target')
  web = stale('collab-wasm', 'src/collab/wasm', ['collab-wasm'], [], join(crates, 'collab-wasm'), target)
}

// The two workspaces build at once: each spends a while linking on one core.
await Promise.all([build(engines), build(web)])

// The single module the Office formats were built into before they were split. Left behind, it
// would let an import of it that was missed keep working here and fail in a clean build.
const engineOut = join(root, 'src/engine/wasm')
if (existsSync(engineOut)) {
  for (const file of readdirSync(engineOut)) {
    if (/^office_wasm(_bg)?\.(js|d\.ts|wasm|wasm\.d\.ts)$/.test(file)) {
      rmSync(join(engineOut, file))
      console.log(`Removed the old ${join('src/engine/wasm', file)}`)
    }
  }
}
