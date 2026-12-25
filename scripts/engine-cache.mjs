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
  for (const [other] of toml.matchAll(/(?<![\w-])office-[a-z\d-]+/g)) if (existsSync(join(crates, other, 'Cargo.toml'))) cratesOf(crates, other, found)
  return found
}

/** What the tools and settings that build a module are, or null if one of them can't say. */
export function toolsKey(crates, commands, environment = process.env, platform = process.platform) {
  // Windows takes a variable's name in any case, and so does Cargo there.
  const env = platform === 'win32' ? Object.fromEntries(Object.entries(environment).map(([k, v]) => [k.toUpperCase(), v])) : environment
  const parts = []
  for (const [cmd, ...args] of commands) {
    const shell = platform === 'win32' && /\.(cmd|bat)$/i.test(cmd)
    const { status, stdout } = spawnSync(shell ? `"${cmd}"` : cmd, args, { cwd: crates, env, encoding: 'utf8', shell })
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

/** Takes a kept module away all at once, so that one half deleted is never found under its key. */
function drop(dir) {
  const away = join(dirname(dir), `.staging-${randomUUID()}`)
  try {
    renameSync(dir, away)
    rmSync(away, { recursive: true, force: true })
  } catch {
    // Another checkout has taken it, or on Windows has one of its files open. Then a later prune does.
  }
}

/** Copies a kept module's files into `out`, and its stamp last. False if it isn't kept, or is damaged. */
export function restore(folder, key, { out, stampPath }, accepts) {
  const from = join(folder, key)
  let text
  try {
    text = readFileSync(join(from, 'stamp.json'), 'utf8')
  } catch {
    return false
  }
  const files = []
  try {
    const stamp = JSON.parse(text)
    if (!accepts(stamp)) return false
    for (const [file, digest] of Object.entries(stamp.outputs)) {
      const bytes = readFileSync(join(from, file))
      if (sha256(bytes) !== digest) throw new Error(`${file} is damaged`)
      files.push([file, bytes])
    }
  } catch (error) {
    // Without this one, the next build is kept in its place.
    console.warn(`Not using a kept engine module: ${error.message}`)
    drop(from)
    return false
  }
  const staged = join(out, `.staging-${randomUUID()}`)
  try {
    mkdirSync(staged, { recursive: true })
    for (const [file, bytes] of files) writeFileSync(join(staged, file), bytes)
    rmSync(stampPath, { force: true })
    for (const [file] of files) renameSync(join(staged, file), join(out, file))
    writeFileSync(stampPath, text)
  } catch (error) {
    // The kept one is fine: it's this checkout that can't be written to.
    console.warn(`Couldn't copy a kept engine module: ${error.message}`)
    return false
  } finally {
    rmSync(staged, { recursive: true, force: true })
  }
  try {
    const now = new Date()
    utimesSync(from, now, now)
  } catch {
    // It only counts as used longer ago than it was.
  }
  return true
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
    if (existsSync(to)) drop(to)
    renameSync(staged, to)
  } catch (error) {
    // Another checkout may have kept the same one at the same moment.
    if (!existsSync(join(to, 'stamp.json'))) console.warn(`Couldn't keep an engine module for other checkouts: ${error.message}`)
  } finally {
    rmSync(staged, { recursive: true, force: true })
  }
  prune(folder, limit)
}

function prune(folder, limit) {
  const kept = []
  for (const name of existsSync(folder) ? readdirSync(folder) : []) {
    const dir = join(folder, name)
    try {
      // (Not a file the system put there, such as .DS_Store.)
      if (!statSync(dir).isDirectory()) continue
      const used = statSync(dir).mtimeMs
      // One being written now is new. An old one was left by a build that was stopped.
      if (name.startsWith('.staging-')) {
        if (Date.now() - used > 3_600_000) rmSync(dir, { recursive: true, force: true })
      } else {
        kept.push({ dir, used, size: readdirSync(dir).reduce((sum, f) => sum + statSync(join(dir, f)).size, 0) })
      }
    } catch {
      // Another checkout has just taken it away.
    }
  }
  let total = 0
  for (const { dir, size } of kept.sort((a, b) => b.used - a.used)) {
    total += size
    if (total > limit) drop(dir)
  }
}
