// Checks crates/collab-wasm (its own workspace excluded from crates/Cargo.toml so the office
// compiler doesn't pull in iroh): runs rustfmt and, unless --fmt-only is given, clippy for
// wasm32-unknown-unknown with the same wasm32 C compiler detection scripts/engine.mjs uses.
import { spawn } from 'node:child_process'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { findExecutable } from './wasm-tools.mjs'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const cwd = join(root, 'crates', 'collab-wasm')
const fmtOnly = process.argv.includes('--fmt-only')

function run(cmd, args, opts) {
  return new Promise((resolve, reject) => {
    const child = spawn(cmd, args, { stdio: 'inherit', ...opts })
    child.on('error', reject)
    child.on('exit', (code, signal) => {
      if (code === 0) resolve()
      else reject(new Error(`${cmd} ${args.join(' ')} ${signal ? `was killed by ${signal}` : `exited with ${code}`}`))
    })
  })
}

await run('cargo', ['fmt', '--all', '--check'], { cwd })
if (fmtOnly) process.exit(0)

const env = { ...process.env }
const cc = findExecutable(env.CC_wasm32_unknown_unknown ?? 'clang', env)
if (!cc) {
  throw new Error(
    `collab-wasm clippy requires a wasm32 C compiler (clang) for ring; install clang or set CC_wasm32_unknown_unknown (or pass --fmt-only).`,
  )
}
env.CC_wasm32_unknown_unknown = cc
env.AR_wasm32_unknown_unknown ??= findExecutable('llvm-ar', env) ?? 'llvm-ar'

await run('cargo', ['clippy', '--target', 'wasm32-unknown-unknown', '--all-targets', '--', '-D', 'warnings'], { cwd, env })
