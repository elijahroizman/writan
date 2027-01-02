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

/** An unsigned number as WebAssembly writes it. */
function leb(n) {
  const out = []
  do {
    out.push((n & 127) | (n > 127 ? 128 : 0))
    n >>>= 7
  } while (n)
  return Buffer.from(out)
}

/** A signed one, for an address in `i32.const`. */
function signedLeb(n) {
  const out = []
  for (;;) {
    const byte = n & 127
    n >>= 7
    const last = (n === 0 && !(byte & 64)) || (n === -1 && byte & 64)
    out.push(last ? byte : byte | 128)
    if (last) return Buffer.from(out)
  }
}

/** A module's sections, as [id, contents]. */
function sectionsOf(bytes) {
  const out = []
  for (let at = 8; at < bytes.length; ) {
    const id = bytes[at++]
    const [length, start] = readLeb(bytes, at)
    out.push([id, bytes.subarray(start, start + length)])
    at = start + length
  }
  return out
}

/** The number at `at`, and where it ends. `signed` as in `i32.const`. */
function readLeb(bytes, at, signed = false) {
  let value = 0
  let shift = 0
  let byte
  do {
    byte = bytes[at++]
    value |= (byte & 127) << shift
    shift += 7
  } while (byte & 128)
  if (signed && shift < 32 && byte & 64) value |= -1 << shift
  return [signed ? value : value >>> 0, at]
}

const module = (sections) => Buffer.concat([Buffer.from('\0asm\x01\0\0\0', 'latin1'), ...sections.flatMap(([id, body]) => [Buffer.from([id]), leb(body.length), body])])

/** Data that's written at `address` when a module starts. */
const segment = (address, data) => Buffer.concat([Buffer.from([0, 0x41]), signedLeb(address), Buffer.from([0x0b]), leb(data.length), data])

/**
 * Moves `data` (a table's bytes, exactly as they are in the module) from the module `first` to
 * `second`, which shares its memory and writes them to the same address when it starts. Gives both.
 */
export function moveData(first, second, data) {
  const DATA_COUNT = 12
  const DATA = 11
  const sections = sectionsOf(first)
  const at = sections.findIndex(([id]) => id === DATA)
  const body = at < 0 ? Buffer.alloc(0) : sections[at][1]
  const found = body.indexOf(data)
  if (found < 0 || body.indexOf(data, found + 1) >= 0) throw new Error(`A table that loads on demand is ${found < 0 ? 'not' : 'more than once'} in the module.`)
  let [count, pos] = readLeb(body, 0)
  const segments = []
  let after = null
  let address = null
  for (let i = 0; i < count; i++) {
    const start = pos
    const [flags, afterFlags] = readLeb(body, pos)
    pos = afterFlags
    let base = null
    if (flags === 0) {
      if (body[pos] !== 0x41) throw new Error('A data segment has an address this cannot read.')
      ;[base, pos] = readLeb(body, pos + 1, true)
      pos++
    } else if (flags !== 1) throw new Error('A data segment is of a kind this cannot read.')
    const [length, from] = readLeb(body, pos)
    pos = from + length
    if (found < from || found + data.length > pos) {
      segments.push(body.subarray(start, pos))
      continue
    }
    if (base === null) throw new Error('A table that loads on demand is in data the module places itself.')
    address = base + found - from
    // What's before the table keeps the segment's number. What's after it goes last, so no other's changes.
    segments.push(segment(base, body.subarray(from, found)))
    after = segment(address + data.length, body.subarray(found + data.length, pos))
  }
  if (address === null) throw new Error('A table that loads on demand is not in one piece.')
  segments.push(after)
  sections[at][1] = Buffer.concat([leb(segments.length), ...segments])
  const counted = sections.find(([id]) => id === DATA_COUNT)
  if (counted) counted[1] = leb(segments.length)

  const own = sectionsOf(second)
  const existing = own.find(([id]) => id === DATA)
  const added = segment(address, data)
  if (existing) {
    const [n, rest] = readLeb(existing[1], 0)
    existing[1] = Buffer.concat([leb(n + 1), existing[1].subarray(rest), added])
  } else {
    // After the code, which only custom sections may follow besides.
    const code = own.findIndex(([id]) => id === 10)
    own.splice(code + 1, 0, [DATA, Buffer.concat([leb(1), added])])
  }
  const ownCount = own.find(([id]) => id === DATA_COUNT)
  if (ownCount) ownCount[1] = leb(readLeb(ownCount[1], 0)[0] + 1)
  return [module(sections), module(own)]
}

/** `bytes` with a custom section at the end. */
function withSection(bytes, name, contents) {
  const body = Buffer.concat([leb(Buffer.byteLength(name)), Buffer.from(name), contents])
  return Buffer.concat([bytes, Buffer.from([0]), leb(body.length), body])
}

/** The custom section both halves of a split module carry, with the same contents (src/engine/onDemand.ts). */
const SPLIT_SECTION = 'writan-split'

/**
 * Takes what's only reached through `split.entries` (a Rust module's path) out of the module at
 * `first`, which still has its function names, and puts it in `second`. Both use the first one's
 * memory. The tables in `split.data` (files the source includes) go along: only functions in
 * `split.moved` may read them, since until the second file is here there are zeros in their place.
 * `tools` null, for a build without Binaryen, leaves everything in the first.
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
  let halves = [readFileSync(`${first}.split`), readFileSync(second)]
  for (const table of split.data) halves = moveData(...halves, readFileSync(table))
  for (const [i, to] of [first, second].entries()) writeFileSync(to, withSection(halves[i], SPLIT_SECTION, id))
  rmSync(`${first}.split`)
}

/**
 * Adds `__wbg_reset_state_async(canReset)` beside wasm-bindgen's synchronous `__wbg_reset_state`,
 * using `WebAssembly.instantiate` instead of `new WebAssembly.Instance` so resetting a module over
 * Chromium's 8 MB main-thread sync limit (such as local `wasm-fast` builds) succeeds and stays off
 * the main thread. `canReset`, if given, runs after instantiation and aborts before swapping state.
 */
export function addAsyncReset(js, dts) {
  const fnRe = /export function __wbg_reset_state\s*\(\)\s*\{([\s\S]*?)\r?\n\}/
  const match = fnRe.exec(js)
  if (!match) throw new Error('Expected wasm-bindgen __wbg_reset_state() in generated JS glue.')
  const syncInst = 'wasmInstance = new WebAssembly.Instance(wasmModule, __wbg_get_imports());'
  if (!match[1].includes(syncInst)) {
    throw new Error('Expected synchronous WebAssembly.Instance inside __wbg_reset_state().')
  }
  const asyncBody = match[1].replace(syncInst, 'wasmInstance = instance;').replace(/^\r?\n/, '')
  const asyncFn = [
    '',
    'export async function __wbg_reset_state_async (canReset) {',
    '    const instance = await WebAssembly.instantiate(wasmModule, __wbg_get_imports());',
    '    if (canReset && !canReset()) return false;',
    asyncBody,
    '    return true;',
    '}',
  ].join('\n')
  const end = match.index + match[0].length
  const nextJs = js.slice(0, end) + asyncFn + js.slice(end)

  const dtsDecl = 'export function __wbg_reset_state(): void;'
  if (!dts.includes(dtsDecl)) throw new Error('Expected __wbg_reset_state() declaration in generated .d.ts.')
  const nextDts = dts.replace(
    dtsDecl,
    `${dtsDecl}\nexport function __wbg_reset_state_async(canReset?: () => boolean): Promise<boolean>;`,
  )
  return { js: nextJs, dts: nextDts }
}
