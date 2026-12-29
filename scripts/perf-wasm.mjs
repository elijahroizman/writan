// Deterministic, zero-noise checks on editor WASM bundle sizes and max single function sizes.
//
// Parses WebAssembly binary sections directly in Node (no external tools required, works on
// stripped release `.wasm` assets) to catch bundle bloat and oversized monolithic functions
// (such as `command()` dispatchers that spike browser JIT memory) immediately in CI.
//
// Usage:
//   node scripts/perf-wasm.mjs <main dist> <this dist>   Compare two builds + enforce budgets
//   node scripts/perf-wasm.mjs <dist>                    Inspect one build + enforce budgets
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const WASM_MAGIC = Buffer.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00])
const CODE_SECTION_ID = 10
const KB = 1024

/**
 * Guardrail budgets for the Office editor WASM modules so small PRs cannot ratchet bundle sizes
 * or monolithic JIT function sizes up unchecked. Tighten these as modules shrink.
 */
export const EDITOR_WASM_BUDGETS = {
  'office_word_wasm_bg.wasm': { maxBytes: 3300 * KB, maxFnBytes: 140 * KB },
  'office_word_on_demand.wasm': { maxBytes: 2500 * KB, maxFnBytes: 125 * KB },
  'office_slides_wasm_bg.wasm': { maxBytes: 5750 * KB, maxFnBytes: 425 * KB },
  'office_sheets_wasm_bg.wasm': { maxBytes: 5250 * KB, maxFnBytes: 100 * KB },
  'office_sheets_on_demand.wasm': { maxBytes: 3500 * KB, maxFnBytes: 120 * KB },
  'office_convert_wasm_bg.wasm': { maxBytes: 4750 * KB, maxFnBytes: 180 * KB },
}

export const DEFAULT_THRESHOLDS = {
  bytesRatio: 1.03,
  bytesFloor: 64 * KB,
  maxFnRatio: 1.10,
  maxFnFloor: 16 * KB,
}

function readUleb128(bytes, offset) {
  let value = 0
  let shift = 0
  let pos = offset
  while (pos < bytes.length) {
    const byte = bytes[pos++]
    value |= (byte & 0x7f) << shift
    if ((byte & 0x80) === 0) return [value >>> 0, pos]
    shift += 7
    if (shift > 35) throw new Error(`Invalid LEB128 at byte ${offset}`)
  }
  throw new Error(`Truncated LEB128 at byte ${offset}`)
}

/**
 * Parses a WebAssembly binary's sections and Code section function bodies.
 * Returns `{ bytes, codeBytes, fnCount, maxFnBytes }`.
 */
export function inspectWasmBytes(bytes) {
  if (bytes.length < 8 || !bytes.subarray(0, 8).equals(WASM_MAGIC)) {
    throw new Error('Not a valid WebAssembly v1 binary')
  }
  let codeBytes = 0
  let fnCount = 0
  let maxFnBytes = 0
  for (let at = 8; at < bytes.length; ) {
    const id = bytes[at++]
    const [sectionLen, start] = readUleb128(bytes, at)
    const end = start + sectionLen
    if (end > bytes.length) throw new Error(`Truncated WASM section ${id}`)
    if (id === CODE_SECTION_ID) {
      codeBytes = sectionLen
      const [count, firstBody] = readUleb128(bytes, start)
      fnCount = count
      let pos = firstBody
      for (let i = 0; i < count; i++) {
        const [bodyLen, bodyStart] = readUleb128(bytes, pos)
        const bodyEnd = bodyStart + bodyLen
        if (bodyEnd > end) throw new Error(`Truncated WASM function body ${i}`)
        if (bodyLen > maxFnBytes) maxFnBytes = bodyLen
        pos = bodyEnd
      }
    }
    at = end
  }
  return { bytes: bytes.length, codeBytes, fnCount, maxFnBytes }
}

/** Strips a Vite content hash (`foo-AbCdEf12.wasm` -> `foo.wasm`). */
export function canonicalWasmName(fileName) {
  return fileName.replace(/-[\w-]{8}(\.wasm)$/, '$1')
}

/** Finds and inspects tracked WASM modules in a build directory (or `assets/` subdir). */
export function findWasmAssets(dir, tracked = Object.keys(EDITOR_WASM_BUDGETS)) {
  const wanted = new Set(tracked)
  const found = new Map()
  if (!existsSync(dir)) return found
  const stack = [resolve(dir)]
  while (stack.length) {
    const cur = stack.pop()
    for (const entry of readdirSync(cur, { withFileTypes: true })) {
      const full = join(cur, entry.name)
      if (entry.isDirectory()) {
        stack.push(full)
        continue
      }
      if (!entry.name.endsWith('.wasm')) continue
      const name = canonicalWasmName(entry.name)
      if (!wanted.has(name)) continue
      const raw = readFileSync(full)
      found.set(name, { name, path: full, ...inspectWasmBytes(raw) })
    }
  }
  return found
}

const fmtKb = (n) => `${(n / KB).toFixed(1)} KB`
const fmtSignedPct = (base, head) => {
  if (!base) return 'n/a'
  const pct = Math.round(((head - base) / base) * 1000) / 10
  return `${pct > 0 ? '+' : ''}${pct}%`
}
const fmtSignedKb = (diff) => `${diff > 0 ? '+' : ''}${(diff / KB).toFixed(1)} KB`

/**
 * Compares editor WASM sizes and max single function sizes between `mainDir` and `headDir`,
 * and enforces absolute budgets on `headDir`.
 */
export function compareWasmBuilds(mainDir, headDir, budgets = EDITOR_WASM_BUDGETS, thresholds = DEFAULT_THRESHOLDS) {
  const names = Object.keys(budgets)
  const baseMap = mainDir ? findWasmAssets(mainDir, names) : new Map()
  const headMap = findWasmAssets(headDir, names)
  const rows = []
  const regressions = []

  for (const name of names) {
    const head = headMap.get(name)
    const base = baseMap.get(name) ?? null
    const budget = budgets[name]
    if (!head) {
      regressions.push(`${name} missing from ${headDir}`)
      rows.push({
        name,
        base,
        head: null,
        budget,
        bytesDiff: null,
        fnDiff: null,
        bytesWorse: false,
        fnWorse: false,
        bytesOverBudget: false,
        fnOverBudget: false,
        missing: true,
      })
      continue
    }
    const bytesDiff = base ? head.bytes - base.bytes : null
    const fnDiff = base ? head.maxFnBytes - base.maxFnBytes : null
    // Moving code out of a primary `*_wasm_bg.wasm` into its `*_on_demand.wasm` companion
    // intentionally grows the on-demand chunk while shrinking initial load and net size.
    const primaryName = name.endsWith('_on_demand.wasm') ? name.replace(/_on_demand\.wasm$/, '_wasm_bg.wasm') : null
    const primaryShrank =
      primaryName && baseMap.has(primaryName) && headMap.has(primaryName)
        ? baseMap.get(primaryName).bytes - headMap.get(primaryName).bytes
        : 0
    const shiftedFromPrimary = Boolean(bytesDiff && bytesDiff > 0 && primaryShrank >= bytesDiff)
    const bytesWorse = Boolean(base && !shiftedFromPrimary && head.bytes > base.bytes * thresholds.bytesRatio && bytesDiff > thresholds.bytesFloor)
    const fnWorse = Boolean(base && head.maxFnBytes > base.maxFnBytes * thresholds.maxFnRatio && fnDiff > thresholds.maxFnFloor)
    const bytesOverBudget = Boolean(budget?.maxBytes && head.bytes > budget.maxBytes)
    const fnOverBudget = Boolean(budget?.maxFnBytes && head.maxFnBytes > budget.maxFnBytes)

    if (bytesWorse) {
      regressions.push(`${name} size: ${fmtKb(base.bytes)} on main, ${fmtKb(head.bytes)} here (${fmtSignedKb(bytesDiff)}, ${fmtSignedPct(base.bytes, head.bytes)})`)
    }
    if (fnWorse) {
      regressions.push(`${name} maxFn: ${fmtKb(base.maxFnBytes)} on main, ${fmtKb(head.maxFnBytes)} here (${fmtSignedKb(fnDiff)}, ${fmtSignedPct(base.maxFnBytes, head.maxFnBytes)})`)
    }
    if (bytesOverBudget) {
      regressions.push(`${name} size ${fmtKb(head.bytes)} exceeds budget ${fmtKb(budget.maxBytes)}`)
    }
    if (fnOverBudget) {
      regressions.push(`${name} maxFn ${fmtKb(head.maxFnBytes)} exceeds budget ${fmtKb(budget.maxFnBytes)}`)
    }

    rows.push({
      name,
      base,
      head,
      budget,
      bytesDiff,
      fnDiff,
      bytesWorse,
      fnWorse,
      bytesOverBudget,
      fnOverBudget,
      missing: false,
    })
  }

  const lines = ['### Editor WASM sizes & max function sizes', '']
  if (mainDir) {
    lines.push('| Module | Size (main) | Size (PR) | Δ Size | Max fn (main) | Max fn (PR) | Δ Max fn |')
    lines.push('| --- | ---: | ---: | ---: | ---: | ---: | ---: |')
    for (const r of rows) {
      if (r.missing) {
        lines.push(
          `| \`${r.name}\` | ${r.base ? fmtKb(r.base.bytes) : 'n/a'} | **missing** | **missing** | ${r.base ? fmtKb(r.base.maxFnBytes) : 'n/a'} | **missing** | **missing** |`,
        )
        continue
      }
      const sizeDelta = r.base ? `${fmtSignedKb(r.bytesDiff)} (${fmtSignedPct(r.base.bytes, r.head.bytes)})` : 'new'
      const fnDelta = r.base ? `${fmtSignedKb(r.fnDiff)} (${fmtSignedPct(r.base.maxFnBytes, r.head.maxFnBytes)})` : 'new'
      const sizeCell = r.bytesWorse || r.bytesOverBudget ? `**${sizeDelta}**` : sizeDelta
      const fnCell = r.fnWorse || r.fnOverBudget ? `**${fnDelta}**` : fnDelta
      lines.push(
        `| \`${r.name}\` | ${r.base ? fmtKb(r.base.bytes) : 'n/a'} | ${fmtKb(r.head.bytes)} | ${sizeCell} | ${r.base ? fmtKb(r.base.maxFnBytes) : 'n/a'} | ${fmtKb(r.head.maxFnBytes)} | ${fnCell} |`,
      )
    }
  } else {
    lines.push('| Module | Size | Budget | Max fn | Max fn budget | Functions |')
    lines.push('| --- | ---: | ---: | ---: | ---: | ---: |')
    for (const r of rows) {
      if (r.missing) {
        lines.push(
          `| \`${r.name}\` | **missing** | ${fmtKb(r.budget.maxBytes)} | **missing** | ${fmtKb(r.budget.maxFnBytes)} | 0 |`,
        )
        continue
      }
      lines.push(
        `| \`${r.name}\` | ${fmtKb(r.head.bytes)} | ${fmtKb(r.budget.maxBytes)} | ${fmtKb(r.head.maxFnBytes)} | ${fmtKb(r.budget.maxFnBytes)} | ${r.head.fnCount} |`,
      )
    }
  }
  lines.push('')
  return { rows, regressions, report: lines.join('\n') }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dirs = process.argv.slice(2).filter((a) => !a.startsWith('--')).map((d) => resolve(d))
  if (dirs.length < 1 || dirs.length > 2) {
    console.error('Usage: node scripts/perf-wasm.mjs [<main dist>] <this dist>')
    process.exit(2)
  }
  const [mainDir, headDir] = dirs.length === 2 ? dirs : [null, dirs[0]]
  const { rows, regressions, report } = compareWasmBuilds(mainDir, headDir)
  if (!rows.length) {
    console.error(`No tracked editor WASM files found in ${headDir}`)
    process.exit(1)
  }
  console.log(report)
  if (regressions.length) {
    console.error('WASM regressions / budget breaches:\n' + regressions.map((r) => `- ${r}`).join('\n'))
    process.exit(1)
  }
}
