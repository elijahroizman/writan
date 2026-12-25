// Runs CI's fast checks for what you changed, so a mistake shows in seconds instead of after a push.
//
//   npm run check:changed              what differs from where this branch left origin/main
//   npm run check:changed -- <ref>     what differs from where it left <ref>
//   npm run check:changed -- --list    print the checks without running them
//
// Uncommitted and untracked files count. CI still runs everything else: the browser tests, the
// performance check, the engine's WebAssembly build, and other systems.
import { execFileSync, spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { availableParallelism, freemem } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = fileURLToPath(new URL('..', import.meta.url))
const TIMEOUT = 10 * 60_000

/** The checks for these changed paths: a name, a command, where it runs, and whether it's Cargo's. */
export function checksFor(paths) {
  const changed = (...patterns) => paths.some((path) => patterns.some((p) => p.test(path)))
  const crates = [...new Set(paths.map((p) => /^crates\/(office-[a-z-]+)\//.exec(p)?.[1]).filter(Boolean))].sort()
  const workspace = changed(/^crates\/(Cargo\.(toml|lock)|\.cargo\/)/, /^\.cargo\//)
  const app = changed(/^src-tauri\/.*\.(rs|toml|lock)$/, /^\.cargo\//, /^crates\/collab-wasm\/src\/words\.rs$/)
  const cargo = (name, args, cwd) => ({ name, cmd: ['cargo', ...args], cwd, cargo: true })
  const node = (name, ...args) => ({ name, cmd: [process.execPath, ...args], cwd: '.' })
  const checks = []
  if (paths.length) checks.push(node('Repo checks', 'scripts/test-repo.mjs'))
  if (changed(/^(src|plugins)\/.*\.(ts|tsx)$/, /^(package(-lock)?|tsconfig)\.json$/, /^vite\.config\.ts$/)) checks.push(node('Types', 'scripts/typecheck.mjs'))
  if (changed(/^src\//, /^tests\/properties\//, /^package(-lock)?\.json$/)) checks.push(node('Property tests', '--test', 'tests/properties/*.test.mjs'))
  if (changed(/^worker\//)) checks.push(node('Worker tests', '--test', 'worker/writan-join/test/index.test.js', 'worker/writan-report/test/index.test.js'))
  if (changed(/^scripts\/(check-)?nightly\.mjs$/)) checks.push(node('Nightly scripts', 'scripts/check-nightly.mjs'))
  if (changed(/^crates\/collab-wasm\//)) checks.push({ ...node('Collaboration client', 'scripts/check-collab-wasm.mjs'), cargo: true })
  if (crates.length || workspace) {
    const packages = workspace ? ['--workspace'] : crates.flatMap((c) => ['-p', c])
    checks.push(cargo('Engine format', ['fmt', '--all', '--check'], 'crates'))
    checks.push(cargo('Engine lint', ['clippy', ...packages, '--all-targets', '--all-features', '--', '-D', 'warnings'], 'crates'))
  }
  if (app) {
    checks.push(cargo('App format', ['fmt', '--all', '--check'], 'src-tauri'))
    checks.push(cargo('App lint', ['clippy', '--workspace', '--exclude', 'collab-relay', '--all-targets', '--', '-D', 'warnings'], 'src-tauri'))
  }
  return checks
}

const git = (...args) => execFileSync('git', args, { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 26 })

function changedPaths(ref) {
  const base = git('merge-base', ref, 'HEAD').trim()
  const list = (...args) => git(...args).split('\0').filter(Boolean)
  return [...new Set([...list('diff', '--name-only', '--no-renames', '-z', base), ...list('ls-files', '--others', '--exclude-standard', '-z')])]
}

function run({ name, cmd: [bin, ...args], cwd }) {
  const started = performance.now()
  return new Promise((resolve) => {
    const child = spawn(bin, args, { cwd: join(ROOT, cwd), stdio: ['ignore', 'pipe', 'pipe'] })
    const output = []
    child.stdout.on('data', (chunk) => output.push(chunk))
    child.stderr.on('data', (chunk) => output.push(chunk))
    const timer = setTimeout(() => child.kill('SIGKILL'), TIMEOUT)
    const done = (ok, why) => {
      clearTimeout(timer)
      if (!ok) process.stdout.write(`\n── ${name} failed (${why}) ──\n${Buffer.concat(output)}\n`)
      console.log(`${ok ? '✓' : '✗'} ${name} (${((performance.now() - started) / 1000).toFixed(1)} s)`)
      resolve(ok)
    }
    child.once('error', (error) => done(false, error.message))
    child.once('close', (code, signal) => done(code === 0, signal ? `stopped by ${signal}` : `exit ${code}`))
  })
}

async function main() {
  const args = process.argv.slice(2)
  const paths = changedPaths(args.find((a) => !a.startsWith('--')) ?? 'origin/main')
  let checks = checksFor(paths)
  // The types of the engines' modules come from building them, so without them every import fails.
  const untyped = !existsSync(join(ROOT, 'src/engine/wasm/engine-id.json'))
  if (untyped && checks.some((c) => c.name === 'Types')) {
    console.log('Types not checked: the engine isn’t built here. Run `npm run engine:fast` first.')
    checks = checks.filter((c) => c.name !== 'Types')
  }
  if (!checks.length) return console.log('Nothing changed.')
  if (args.includes('--list')) return checks.forEach((c) => console.log(`${c.name}: ${c.cmd.join(' ').replace(process.execPath, 'node')}  (${c.cwd})`))
  if (!existsSync(join(ROOT, 'node_modules'))) throw new Error('Run npm ci first.')
  console.log(`${paths.length} files changed: ${checks.map((c) => c.name).join(', ')}`)
  // Cargo uses every core by itself and locks its target folder, so its checks take turns beside
  // the others, which are short. On a small or busy computer everything takes turns.
  const roomy = availableParallelism() >= 4 && freemem() > 2 * 2 ** 30
  const queues = roomy ? [checks.filter((c) => c.cargo), ...checks.filter((c) => !c.cargo).map((c) => [c])] : [checks]
  const results = await Promise.all(queues.map(async (queue) => {
    const passed = []
    for (const check of queue) passed.push(await run(check))
    return passed
  }))
  process.exitCode = results.flat().every(Boolean) ? 0 : 1
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main()
