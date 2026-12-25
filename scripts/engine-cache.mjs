// Keeps the modules scripts/engine.mjs builds in one folder for every checkout on this computer, so
// a new worktree, or a branch switched back to, copies them in a moment instead of compiling the
// same code again. Only modules built from exactly the same code by the same tools are used.
//
// WRITAN_ENGINE_CACHE names another folder, or turns this off with 0. CI has caches of its own.
import { spawnSync } from 'node:child_process'
import { createHash, randomUUID } from 'node:crypto'
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { dirname, join, relative, resolve, sep } from 'node:path'

/** The most the folder may hold. The modules used longest ago go first. */
const LIMIT = 500 * 2 ** 20

export function cacheFolder(env = process.env, platform = process.platform, home = homedir()) {
  const set = env.WRITAN_ENGINE_CACHE
  if (set === '0' || (!set && env.CI)) return null
  if (set) return resolve(set)
  const caches = platform === 'win32' ? env.LOCALAPPDATA || join(home, 'AppData', 'Local') : platform === 'darwin' ? join(home, 'Library', 'Caches') : env.XDG_CACHE_HOME || join(home, '.cache')
  return join(caches, 'writan-dev', 'engine')
}

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex')

function filesIn(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    if (e.name === 'target') return []
    return e.isDirectory() ? filesIn(join(dir, e.name)) : [join(dir, e.name)]
  })
}

/** `name` and every crate in crates/ it's built from. */
export function cratesOf(crates, name, found = new Set()) {
  if (found.has(name)) return found
  found.add(name)
  // Any mention of another crate counts, except in a comment, so no way to write one is missed.
  const toml = readFileSync(join(crates, name, 'Cargo.toml'), 'utf8').replace(/^\s*#.*$/gm, '')
  for (const [other] of toml.matchAll(/(?<![\w-])office-[a-z-]+/g)) if (existsSync(join(crates, other, 'Cargo.toml'))) cratesOf(crates, other, found)
  return found
}

/** What the tools and settings that build a module are, or null if one of them can't say. */
export function toolsKey(crates, commands, env = process.env) {
  const parts = []
  for (const [cmd, ...args] of commands) {
    const { status, stdout } = spawnSync(cmd, args, { cwd: crates, env, encoding: 'utf8', shell: process.platform === 'win32' && /\.(cmd|bat)$/i.test(cmd) })
    if (status !== 0) return null
    parts.push([args.join(' '), stdout])
  }
  const settings = Object.entries(env).filter(([k]) => /^(CARGO_(PROFILE|BUILD|TARGET|ENCODED|UNSTABLE)|RUSTC|RUSTFLAGS)/.test(k) && k !== 'CARGO_TARGET_DIR')
  parts.push(settings.sort(([a], [b]) => (a < b ? -1 : 1)))
  const configs = [env.CARGO_HOME || join(homedir(), '.cargo')]
  for (let dir = crates; ; dir = dirname(dir)) {
    configs.push(join(dir, '.cargo'))
    if (dir === dirname(dir)) break
  }
  for (const file of new Set(configs.flatMap((dir) => [join(dir, 'config.toml'), join(dir, 'config')]))) if (existsSync(file)) parts.push(readFileSync(file, 'utf8'))
  return sha256(JSON.stringify(parts))
}

/** A key for one module: every file it's built from, and `recipe`, whatever else decides the result. */
export function moduleKey(crates, pkg, recipe) {
  const hash = createHash('sha256').update(JSON.stringify(recipe))
  // Every crate's Cargo.toml, since crates built together share their dependencies' features.
  const tomls = readdirSync(crates).map((name) => join(crates, name, 'Cargo.toml')).filter(existsSync)
  const files = [join(crates, 'Cargo.toml'), join(crates, 'Cargo.lock'), ...tomls, ...[...cratesOf(crates, pkg)].flatMap((name) => filesIn(join(crates, name)))]
  for (const file of [...new Set(files)].sort()) {
    const bytes = readFileSync(file)
    hash.update(`\0${relative(crates, file).split(sep).join('/')}\0${bytes.length}\0`).update(bytes)
  }
  return hash.digest('hex')
}

/** Copies a kept module's files into `out`, and its stamp last. False if it isn't kept, or is damaged. */
export function restore(folder, key, { out, stampPath }, accepts) {
  const from = join(folder, key)
  const staged = join(out, `.staging-${randomUUID()}`)
  try {
    const text = readFileSync(join(from, 'stamp.json'), 'utf8')
    const stamp = JSON.parse(text)
    if (!accepts(stamp)) return false
    mkdirSync(staged, { recursive: true })
    for (const [file, digest] of Object.entries(stamp.outputs)) {
      copyFileSync(join(from, file), join(staged, file))
      if (sha256(readFileSync(join(staged, file))) !== digest) throw new Error(`${file} is damaged`)
    }
    rmSync(stampPath, { force: true })
    // (Their times are now's: a copy can keep the original's, which would look older than the code.)
    const now = new Date()
    for (const file of Object.keys(stamp.outputs)) {
      utimesSync(join(staged, file), now, now)
      renameSync(join(staged, file), join(out, file))
    }
    writeFileSync(stampPath, text)
    utimesSync(from, now, now)
    return true
  } catch (error) {
    if (error.code !== 'ENOENT') {
      console.warn(`Not using a kept engine module: ${error.message}`)
      rmSync(from, { recursive: true, force: true })
    }
    return false
  } finally {
    rmSync(staged, { recursive: true, force: true })
  }
}

/** Keeps a module that was just built. Never fails the build: a full disk only means it isn't kept. */
export function keep(folder, key, { out, stampPath }, limit = LIMIT) {
  const to = join(folder, key)
  const staged = join(folder, `.staging-${randomUUID()}`)
  try {
    if (existsSync(join(to, 'stamp.json'))) return
    mkdirSync(staged, { recursive: true })
    const stamp = readFileSync(stampPath, 'utf8')
    for (const file of Object.keys(JSON.parse(stamp).outputs)) copyFileSync(join(out, file), join(staged, file))
    writeFileSync(join(staged, 'stamp.json'), stamp)
    renameSync(staged, to)
    prune(folder, limit)
  } catch (error) {
    // Another checkout may have kept the same one at the same moment.
    if (!existsSync(join(to, 'stamp.json'))) console.warn(`Couldn't keep an engine module for other checkouts: ${error.message}`)
  } finally {
    rmSync(staged, { recursive: true, force: true })
  }
}

function prune(folder, limit) {
  const kept = readdirSync(folder).map((name) => {
    const dir = join(folder, name)
    return { dir, used: statSync(dir).mtimeMs, size: readdirSync(dir).reduce((sum, f) => sum + statSync(join(dir, f)).size, 0) }
  })
  let total = 0
  for (const { dir, used, size } of kept.sort((a, b) => b.used - a.used)) {
    total += size
    // One being written now is new, so an old one was left by a build that was stopped.
    if (total > limit || (dir.includes('.staging-') && Date.now() - used > 3_600_000)) rmSync(dir, { recursive: true, force: true })
  }
}
