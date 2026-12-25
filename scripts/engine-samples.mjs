// Discovers and runs only the crates/ tests that depend on OFFICE_SAMPLES or #[ignore]
// (real-file roundtrips, LibreOffice interop, and big_sheets), avoiding recompiling and
// re-running the 700+ unit/integration tests already covered by `engine-test`.
//
// Uses `cargo metadata` so custom target paths, binaries, and library targets (`lib`, `rlib`,
// `cdylib`, `dylib`, `staticlib`, `proc-macro`) are resolved accurately, passes `--all-features`
// across unified package groups so feature-gated tests (e.g. `cli`) are never omitted, and runs
// ignored doctests in the doctest phase.
//
// Flags:
//   --dry-run         Print the discovered cargo test commands without executing them.
//   --compile-only    Compile the discovered test targets (`--no-run`) without running them.
//   --verify-ignored  Compare Cargo/nextest's actual ignored test list against the discovered
//                     ignored targets and fail if any ignored test would be skipped. Arguments
//                     after it choose the packages to list, as for Cargo; the default is all.

import { execFileSync, spawn } from 'node:child_process'
import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const cratesDir = join(root, 'crates')
const dryRun = process.argv.includes('--dry-run')
const compileOnly = process.argv.includes('--compile-only')
const verifyIgnored = process.argv.includes('--verify-ignored')
const verifyPackages = verifyIgnored ? process.argv.slice(process.argv.indexOf('--verify-ignored') + 1) : []

const LIB_KINDS = new Set(['lib', 'rlib', 'cdylib', 'dylib', 'staticlib', 'proc-macro'])

function readWorkspaceMetadata() {
  const raw = execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], {
    cwd: cratesDir,
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
  })
  return JSON.parse(raw)
}

function walkRsFiles(dir, out = []) {
  if (!existsSync(dir)) return out
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.')) continue
    const full = join(dir, entry.name)
    if (entry.isDirectory()) walkRsFiles(full, out)
    else if (entry.name.endsWith('.rs')) out.push(full)
  }
  return out
}

function scanText(text) {
  return {
    usesSamples: /\bOFFICE_SAMPLES\b/.test(text),
    // Matches #[ignore], #[ignore = "..."], and #[cfg_attr(..., ignore)].
    hasIgnored: /#\[[^\]]*\bignore\b/.test(text),
  }
}

// Resolve `mod foo;` and `#[path = "..."] mod foo;` declarations recursively relative to a Rust
// file (handling both `<dir>/<mod>.rs`, `<dir>/<mod>/mod.rs`, and Rust 2018 `<dir>/<stem>/<mod>.rs`
// layouts) so nested test helpers are scanned alongside the test target.
function collectTargetFiles(entryFile, pkgRoot) {
  const visited = new Set()
  const queue = [resolve(entryFile)]
  const rootPrefix = resolve(pkgRoot)
  while (queue.length) {
    const file = queue.pop()
    if (visited.has(file) || !existsSync(file)) continue
    visited.add(file)
    const text = readFileSync(file, 'utf8')
    const baseDir = dirname(file)
    const stem = basename(file, '.rs')
    const searchDirs = [baseDir]
    if (stem !== 'mod' && stem !== 'lib' && stem !== 'main') {
      searchDirs.push(join(baseDir, stem))
    }

    for (const m of text.matchAll(/#\[\s*path\s*=\s*"([^"]+)"\s*\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*;/g)) {
      for (const dir of searchDirs) {
        const candidate = resolve(dir, m[1])
        if (candidate.startsWith(rootPrefix) && existsSync(candidate)) queue.push(candidate)
      }
    }

    for (const m of text.matchAll(/\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/g)) {
      const modName = m[1]
      for (const dir of searchDirs) {
        for (const candidate of [join(dir, `${modName}.rs`), join(dir, modName, 'mod.rs')]) {
          if (candidate.startsWith(rootPrefix) && existsSync(candidate)) queue.push(candidate)
        }
      }
    }
  }
  return [...visited]
}

function targetSelector(target) {
  if (target.kind.some((k) => LIB_KINDS.has(k))) return { flag: '--lib', name: null }
  if (target.kind.includes('bin')) return { flag: '--bin', name: target.name }
  if (target.kind.includes('test')) return { flag: '--test', name: target.name }
  return null
}

function discoverTargets() {
  const meta = readWorkspaceMetadata()
  const memberSet = new Set(meta.workspace_members)
  const sampleTargets = []
  const ignoredTargets = []

  for (const pkg of meta.packages) {
    if (!memberSet.has(pkg.id)) continue
    const pkgRoot = dirname(pkg.manifest_path)

    for (const target of pkg.targets) {
      if (!target.test) continue
      const selector = targetSelector(target)
      if (!selector) continue

      const files =
        selector.flag === '--lib'
          ? walkRsFiles(dirname(target.src_path))
          : collectTargetFiles(target.src_path, pkgRoot)

      let usesSamples = false
      let hasIgnored = false
      for (const file of files) {
        const hit = scanText(readFileSync(file, 'utf8'))
        if (hit.usesSamples) usesSamples = true
        if (hit.hasIgnored) hasIgnored = true
      }
      if (usesSamples) sampleTargets.push({ pkg: pkg.name, ...selector })
      if (hasIgnored) ignoredTargets.push({ pkg: pkg.name, ...selector })
    }
  }
  return { sampleTargets, ignoredTargets }
}

// Verify against Cargo/nextest's actual ignored test listing (run in `engine-test` right after
// compiling each group of crates) so macro-generated or exotic ignored tests can never be missed.
function verifyIgnoredCoverage(ignoredTargets) {
  const covered = new Set(
    ignoredTargets.map((t) =>
      t.flag === '--lib' ? `${t.pkg}::lib` : t.flag === '--bin' ? `${t.pkg}::bin/${t.name}` : `${t.pkg}::${t.name}`,
    ),
  )
  const raw = execFileSync(
    'cargo',
    ['nextest', 'list', ...(verifyPackages.length ? verifyPackages : ['--workspace']), '--all-features', '--run-ignored', 'only', '--message-format', 'json'],
    { cwd: cratesDir, encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 },
  )
  const listing = JSON.parse(raw)
  const missing = []
  let totalIgnored = 0
  for (const suite of Object.values(listing['rust-suites'] ?? {})) {
    const ignoredTests = Object.values(suite.testcases ?? {}).filter((tc) => {
      if (tc?.ignored !== true) return false
      const status = tc['filter-match']?.status
      return !status || status === 'matches'
    })
    if (!ignoredTests.length) continue
    totalIgnored += ignoredTests.length
    const pkg = suite['package-name']
    const kind = suite.kind
    const binName = suite['binary-name']
    const key = LIB_KINDS.has(kind) ? `${pkg}::lib` : kind === 'bin' ? `${pkg}::bin/${binName}` : `${pkg}::${binName}`
    if (!covered.has(key)) {
      missing.push(`${key} (${ignoredTests.length} ignored test(s))`)
    }
  }
  if (missing.length) {
    throw new Error(
      `engine-samples.mjs missed ignored Cargo test target(s):\n  - ${missing.join('\n  - ')}\nUpdate scripts/engine-samples.mjs discovery so engine-samples runs them.`,
    )
  }
  console.log(`Verified all ${totalIgnored} ignored test(s) of ${verifyPackages.join(' ') || 'the workspace'} are covered by engine-samples.mjs (${covered.size} targets).`)
}

// Group targets by identical package sets so Cargo compiles shared workspace crates (e.g.
// office-core) once under one unified `--all-features` graph.
function groupByPackages(targets) {
  const byTarget = new Map()
  for (const t of targets) {
    const tKey = `${t.flag}:${t.name ?? ''}`
    if (!byTarget.has(tKey)) byTarget.set(tKey, { flag: t.flag, name: t.name, pkgs: new Set() })
    byTarget.get(tKey).pkgs.add(t.pkg)
  }
  const byPkgSet = new Map()
  for (const entry of byTarget.values()) {
    const pkgs = [...entry.pkgs].sort()
    const pKey = pkgs.join(',')
    if (!byPkgSet.has(pKey)) byPkgSet.set(pKey, { pkgs, targets: [] })
    byPkgSet.get(pKey).targets.push({ flag: entry.flag, name: entry.name })
  }
  return [...byPkgSet.values()].sort((a, b) => b.pkgs.length - a.pkgs.length)
}

function buildCargoArgs(group, extraPrefix = [], extraSuffix = []) {
  const args = ['test', '--all-features', ...extraPrefix]
  for (const pkg of group.pkgs) args.push('-p', pkg)
  for (const t of group.targets) {
    args.push(t.flag)
    if (t.name) args.push(t.name)
  }
  if (extraSuffix.length) args.push('--', ...extraSuffix)
  return args
}

function runCargo(args) {
  if (dryRun) {
    console.log(`cargo ${args.join(' ')}`)
    return Promise.resolve()
  }
  return new Promise((resolvePromise, reject) => {
    const child = spawn('cargo', args, { cwd: cratesDir, stdio: 'inherit' })
    child.on('error', reject)
    child.on('exit', (code, signal) => {
      if (code === 0) resolvePromise()
      else reject(new Error(`cargo ${args.join(' ')} ${signal ? `was killed by ${signal}` : `exited with ${code}`}`))
    })
  })
}

const { sampleTargets, ignoredTargets } = discoverTargets()
if (!sampleTargets.length && !ignoredTargets.length) {
  throw new Error('No OFFICE_SAMPLES or #[ignore] test targets found under crates/')
}

if (verifyIgnored) {
  verifyIgnoredCoverage(ignoredTargets)
} else if (compileOnly) {
  for (const group of groupByPackages([...sampleTargets, ...ignoredTargets])) {
    await runCargo(buildCargoArgs(group, ['--no-run']))
  }
} else {
  for (const group of groupByPackages(sampleTargets)) {
    await runCargo(buildCargoArgs(group))
  }
  // Run distinct ignored groups concurrently (e.g. LibreOffice other_apps alongside big_sheets).
  // Ignored doctests run in `engine-test` where all workspace crates are already compiled.
  await Promise.all(
    groupByPackages(ignoredTargets).map((group) => runCargo(buildCargoArgs(group, [], ['--ignored']))),
  )
}
