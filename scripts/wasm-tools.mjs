// Shared PATH executable lookup for wasm32 C toolchain binaries (clang, llvm-ar) across
// Linux, macOS, and Windows (supporting versioned names like clang-18 and Windows PATHEXT), and
// taking a module's rarely needed code out into a second file.
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { accessSync, constants, existsSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { devNull } from 'node:os'
import { delimiter, join } from 'node:path'

function isExecutableFile(filePath, platform = process.platform) {
  try {
    if (!statSync(filePath).isFile()) return false
    if (platform !== 'win32') accessSync(filePath, constants.X_OK)
    return true
  } catch {
    return false
  }
}

function escapeRegExp(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

function envValue(env, key, isWin) {
  if (env[key] !== undefined) return env[key]
  if (!isWin) return undefined
  const lower = key.toLowerCase()
  for (const [k, v] of Object.entries(env)) {
    if (k.toLowerCase() === lower) return v
  }
  return undefined
}

/**
 * Resolves `name` (or an explicit path) on PATH. Matches exact names, versioned binaries
 * (`llvm-ar-18`, `clang-19`), and Windows executable extensions (`PATHEXT` / `.exe`).
 */
export function findExecutable(name, env = process.env, platform = process.platform) {
  if (!name) return null
  const isWin = platform === 'win32'
  const exts = isWin
    ? (envValue(env, 'PATHEXT', true) ?? '.EXE;.CMD;.BAT;.COM').split(';').filter(Boolean).map((e) => e.toLowerCase())
    : []
  const hasExplicitExt = isWin && exts.some((ext) => name.toLowerCase().endsWith(ext))

  if (/[\\/]/.test(name)) {
    if (isExecutableFile(name, platform)) return name
    if (isWin && !hasExplicitExt) {
      for (const ext of exts) {
        if (isExecutableFile(name + ext, platform)) return name + ext
        if (isExecutableFile(name + ext.toUpperCase(), platform)) return name + ext.toUpperCase()
      }
    }
    return null
  }

  const escaped = escapeRegExp(name)
  const matcher = isWin
    ? hasExplicitExt
      ? new RegExp(`^${escaped}$`, 'i')
      : new RegExp(`^${escaped}(?:-(\\d+))?(?:${exts.map(escapeRegExp).join('|')})$`, 'i')
    : new RegExp(`^${escaped}(?:-(\\d+))?$`)

  const pathVar = envValue(env, 'PATH', isWin) ?? ''
  const sep = isWin ? ';' : delimiter
  for (const dir of pathVar.split(sep)) {
    if (!dir || !existsSync(dir)) continue
    let entries
    try {
      entries = readdirSync(dir)
    } catch {
      continue
    }
    const matches = []
    for (const file of entries) {
      const m = matcher.exec(file)
      if (!m) continue
      const full = join(dir, file)
      if (!isExecutableFile(full, platform)) continue
      // Prefer exact (unversioned) name, then highest numeric suffix; on Windows prefer .exe over batch shims.
      const baseRank = m[1] ? Number(m[1]) : 1e9
      const extRank = isWin ? (file.toLowerCase().endsWith('.exe') ? 1 : 0) : 0
      matches.push({ full, rank: baseRank * 2 + extRank })
    }
    if (matches.length) {
      matches.sort((a, b) => b.rank - a.rank)
      return matches[0].full
    }
  }
  return null
}

/** Runs a Binaryen tool, giving what it prints. */
function binaryen(tool, args) {
  const ran = spawnSync(tool, args, { encoding: 'utf8', maxBuffer: 1 << 30 })
  if (ran.error) throw ran.error
  if (ran.status !== 0) throw new Error(`${tool} failed:\n${ran.stderr}`)
  return ran.stdout
}

/** A function's name without the crate hashes rustc puts in it, which change with every compiler. */
const plainName = (name) => name.replace(/\[[0-9a-f]{12,16}\]/g, '').replaceAll('\\', '')

/**
 * Which functions are only reached through the ones `isEntry` picks, from the call graph
 * `wasm-opt --print-call-graph` prints. Anything exported or called through a table stays.
 */
export function onlyThrough(callGraph, isEntry) {
  const calls = new Map()
  const names = []
  const roots = []
  // The first lines are the graph's key.
  for (const line of callGraph.slice(callGraph.indexOf('\n  }\n') + 5).split('\n')) {
    const call = /^  "(.*?)" -> "(.*?)"/.exec(line)
    if (call) {
      if (!calls.has(call[1])) calls.set(call[1], [])
      calls.get(call[1]).push(call[2])
      continue
    }
    const node = /^  "(.*?)" \[style="filled(, rounded)?"(?:, fillcolor="(\w+)")?/.exec(line)
    if (!node) continue
    names.push(node[1])
    if (node[2] || node[3] === 'gray') roots.push(node[1])
  }
  const reach = (from, enter) => {
    const seen = new Set(from.filter(enter))
    for (const name of seen) for (const next of calls.get(name) ?? []) if (enter(next)) seen.add(next)
    return seen
  }
  const entries = [...new Set(names)].filter((name) => isEntry(plainName(name)))
  const always = reach(roots, (name) => !entries.includes(name))
  return { entries, functions: [...reach(entries, () => true)].filter((name) => !always.has(name)), always }
}

/**
 * Fails when a function `source` lists in `on_demand!` isn't one of the entries found, so the
 * module's names or the macro have changed and its code would stay, or when code that should have
 * moved (`split.moved`, paths of Rust modules) can still be reached another way.
 */
export function checkSplit({ entries, always }, split, source) {
  const found = new Set(entries.map((name) => plainName(name).slice(split.entries.length)))
  const listed = [...(source.split('\non_demand! {')[1] ?? '').matchAll(/^    fn (\w+)\(/gm)].map((m) => m[1])
  const gone = listed.filter((name) => !found.has(name))
  if (!listed.length || gone.length) throw new Error(`${split.source}: no function in the module for ${gone.join(', ') || 'any of on_demand!'}`)
  // Closures are left out: one called through a table stays, and so does one the linker merged with
  // the same code elsewhere. A function that came back would bring its caller.
  const stayed = [...always].map(plainName).filter((name) => !name.includes('{closure#') && split.moved.some((path) => name.startsWith(path) || name.startsWith(`<${path}`)))
  if (stayed.length) {
    throw new Error(`Code that loads on demand is back in the module every start downloads. Call it through ${split.source}:\n${stayed.slice(0, 20).join('\n')}`)
  }
}

/** `bytes` with a custom section at the end. */
function withSection(bytes, name, contents) {
  const leb = (n) => {
    const out = []
    do {
      out.push((n & 127) | (n > 127 ? 128 : 0))
      n >>>= 7
    } while (n)
    return Buffer.from(out)
  }
  const body = Buffer.concat([leb(Buffer.byteLength(name)), Buffer.from(name), contents])
  return Buffer.concat([bytes, Buffer.from([0]), leb(body.length), body])
}

/** The custom section both halves of a split module carry, with the same contents (src/engine/onDemand.ts). */
const SPLIT_SECTION = 'writan-split'

/**
 * Takes what's only reached through `split.entries` (a Rust module's path) out of the module at
 * `first`, which still has its function names, and puts it in `second`. Both use the first one's
 * memory. `tools` null, for a build without Binaryen, leaves everything in the first.
 */
export function splitModule({ first, second, split, tools, features }) {
  const whole = readFileSync(first)
  const id = createHash('sha256').update(whole).digest()
  if (!tools) {
    writeFileSync(first, withSection(whole, SPLIT_SECTION, id))
    // Over the size below which Vite would put it in the JavaScript, as every real one is.
    writeFileSync(second, withSection(withSection(Buffer.from('\0asm\x01\0\0\0', 'latin1'), 'padding', Buffer.alloc(8192)), SPLIT_SECTION, id))
    return
  }
  const graph = binaryen(tools.opt, [...features, '--print-call-graph', '-o', devNull, first])
  const found = onlyThrough(graph, (name) => name.startsWith(split.entries))
  checkSplit(found, split, readFileSync(split.source, 'utf8'))
  const { functions } = found
  const list = `${second}.functions`
  writeFileSync(list, functions.join('\n'))
  binaryen(tools.split, ['--split', ...features, '--no-placeholders', '--import-namespace=first', '--export-prefix=%', `--split-funcs=@${list}`, '--strip-debug', first, '-o1', `${first}.split`, '-o2', second])
  rmSync(list)
  for (const [from, to] of [[`${first}.split`, first], [second, second]]) writeFileSync(to, withSection(readFileSync(from), SPLIT_SECTION, id))
  rmSync(`${first}.split`)
}
