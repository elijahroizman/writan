// Builds the document and PDF engines for WebAssembly. The editors load the PDF module on
// demand. The wasm-bindgen CLI version must match the pins in the two wrappers' Cargo.toml.
//
// With --web, also builds crates/collab-wasm, the iroh client the web build joins shared documents
// with (docs/internals/web.md). Its crypto library has C code, so that needs a C compiler that
// targets WebAssembly: clang on Linux, or Homebrew's llvm on a Mac
// (CC_wasm32_unknown_unknown=$(brew --prefix llvm)/bin/clang).

import { spawn } from 'node:child_process'
import { existsSync, readdirSync, statSync } from 'node:fs'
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
function stale(pkg, output, sources, flags = [], cwd = crates) {
  const name = pkg.replaceAll('-', '_')
  const out = join(root, output)
  const built = [name + '_bg.wasm', name + '.js', name + '.d.ts'].map(file => join(out, file))
  const changed = Math.max(shared, ...sources.map(source => newest(join(crates, source))))
  if (!process.argv.includes('--force') && built.every(file => existsSync(file) && statSync(file).mtimeMs >= changed)) return []
  return [{ pkg, name, output, out, flags, cwd }]
}

const run = (cmd, args, opts) =>
  new Promise((resolve, reject) => {
    const child = spawn(cmd, args, { stdio: 'inherit', ...opts })
    child.on('error', reject)
    child.on('exit', code => (code ? reject(new Error(`${cmd} ${args.join(' ')} exited with ${code}`)) : resolve()))
  })

/**
 * Builds a workspace's stale packages with one cargo run, so they compile side by side and share
 * their dependencies, then writes each one's bindings.
 */
async function build(jobs) {
  if (!jobs.length) return
  const { cwd } = jobs[0]
  await run('cargo', ['build', '--release', '--target', 'wasm32-unknown-unknown', ...jobs.flatMap(j => ['-p', j.pkg])], { cwd, env })
  await Promise.all(jobs.map(async ({ name, out, output, flags, pkg }) => {
    const wasm = join(env.CARGO_TARGET_DIR, 'wasm32-unknown-unknown', 'release', name + '.wasm')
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

// The reset function lets src/engine/load.ts drop the document engine's memory once no
// document uses it, and start a fresh instance from the compiled code.
const engines = [
  ...stale('office-wasm', 'src/engine/wasm', ['office-core', 'office-engine', 'office-sheets', 'office-slides', 'office-wasm', 'office-word'], ['--experimental-reset-state-function']),
  ...stale('office-pdf-wasm', 'src/lib/pdf/wasm', ['office-pdf', 'office-pdf-wasm']),
  ...stale('office-ppt-wasm', 'src/engine/ppt/wasm', ['office-ppt-wasm']),
]

let web = []
if (process.argv.includes('--web')) {
  // Unless set already: clang, and LLVM's ar, which knows WebAssembly objects.
  env.CC_wasm32_unknown_unknown ??= 'clang'
  env.AR_wasm32_unknown_unknown ??= onPath('llvm-ar') ?? 'llvm-ar'
  // Its own workspace, with its own lock file (crates/collab-wasm/Cargo.toml).
  web = stale('collab-wasm', 'src/collab/wasm', ['collab-wasm'], [], join(crates, 'collab-wasm'))
}

// The two workspaces build at once: each spends a while linking on one core.
await Promise.all([build(engines), build(web)])
