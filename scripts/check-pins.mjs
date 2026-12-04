// Enforces version alignment: every wasm-bindgen pin or mention across workflows, scripts,
// crates and docs must match crates/Cargo.toml, and every app version file bumped on release
// (package.json, package-lock.json, src-tauri/tauri.conf.json, Cargo.toml, Cargo.lock) must match.

import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO_ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)))

function listTrackedFiles(root) {
  const raw = execFileSync('git', ['ls-files', '-z'], { cwd: root, encoding: 'utf8' })
  return raw.split('\0').filter(Boolean)
}

function readJsonVersion(root, relPath, errors) {
  const full = join(root, relPath)
  if (!existsSync(full)) {
    errors.push(`${relPath}: missing file. Restore ${relPath} so app versions stay aligned.`)
    return null
  }
  const data = JSON.parse(readFileSync(full, 'utf8'))
  return data
}

function readCargoPackageVersion(root, relPath, errors) {
  const full = join(root, relPath)
  if (!existsSync(full)) {
    errors.push(`${relPath}: missing file. Restore ${relPath} so app versions stay aligned.`)
    return null
  }
  const lines = readFileSync(full, 'utf8').split(/\r?\n/)
  let inPackage = false
  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (/^\[/.test(trimmed)) {
      inPackage = trimmed === '[package]'
      continue
    }
    if (!inPackage) continue
    const m = trimmed.match(/^version\s*=\s*"([^"]+)"/)
    if (m) return { version: m[1], line: i + 1 }
  }
  errors.push(`${relPath}: missing [package] version. Set version = "<app version>" in [package].`)
  return null
}

function readCargoLockVersion(root, relPath, pkgName, errors) {
  const full = join(root, relPath)
  if (!existsSync(full)) {
    errors.push(`${relPath}: missing file. Restore ${relPath} so app versions stay aligned.`)
    return null
  }
  const lines = readFileSync(full, 'utf8').split(/\r?\n/)
  let matchedPkg = false
  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (trimmed === '[[package]]') {
      matchedPkg = false
      continue
    }
    if (trimmed === `name = "${pkgName}"`) {
      matchedPkg = true
      continue
    }
    if (matchedPkg) {
      const m = trimmed.match(/^version\s*=\s*"([^"]+)"/)
      if (m) return { version: m[1], line: i + 1 }
    }
  }
  errors.push(`${relPath}: missing [[package]] entry for "${pkgName}". Run cargo check to refresh the lockfile.`)
  return null
}

function findLine(text, pattern) {
  const lines = text.split(/\r?\n/)
  for (let i = 0; i < lines.length; i++) {
    if (pattern.test(lines[i])) return i + 1
  }
  return 1
}

function readWasmBindgenPin(root, errors) {
  const relPath = 'crates/Cargo.toml'
  const full = join(root, relPath)
  if (!existsSync(full)) {
    errors.push(`${relPath}: missing file. Cannot read wasm-bindgen pin.`)
    return null
  }
  const text = readFileSync(full, 'utf8')
  const m = text.match(/^wasm-bindgen\s*=\s*(?:"=([0-9]+\.[0-9]+\.[0-9]+)"|\{[^}]*version\s*=\s*"=([0-9]+\.[0-9]+\.[0-9]+)")/m)
  const version = m?.[1] ?? m?.[2] ?? null
  if (!version) {
    errors.push(`${relPath}: missing exact wasm-bindgen pin (expected wasm-bindgen = "=0.2.x").`)
  }
  return version
}

function scanPatterns(root, file, patterns, expected, errors) {
  const lines = readFileSync(join(root, file), 'utf8').split(/\r?\n/)
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    const reported = new Set()
    for (const pattern of patterns) {
      for (const m of line.matchAll(pattern)) {
        const found = m[1] ?? m[2]
        if (!found || found === expected) continue
        const key = `${i + 1}:${found}`
        if (reported.has(key)) continue
        reported.add(key)
        errors.push(`${file}:${i + 1}: wasm-bindgen ${found} does not match crates/Cargo.toml (${expected}). Update it to ${expected}.`)
      }
    }
  }
}

export function checkPins({ root = REPO_ROOT, tracked } = {}) {
  const files = (tracked ?? listTrackedFiles(root)).map((f) => f.replaceAll('\\', '/'))
  const errors = []

  // 1. wasm-bindgen version alignment.
  const pin = readWasmBindgenPin(root, errors)
  if (pin) {
    const workflowPatterns = [
      /\bWASM_BINDGEN\s*:\s*['"]?([0-9]+\.[0-9]+\.[0-9]+)['"]?/g,
      /\bwasm-bindgen@([0-9]+\.[0-9]+\.[0-9]+)/g,
      /\bwasm-bindgen-cli\s+--version\s+['"]?([0-9]+\.[0-9]+\.[0-9]+)['"]?/g,
    ]
    const scriptPatterns = [
      /\bWASM_BINDGEN\s*[:=]\s*['"]?([0-9]+\.[0-9]+\.[0-9]+)['"]?/g,
      /\bwasm-bindgen@([0-9]+\.[0-9]+\.[0-9]+)/g,
      /\bwasm-bindgen-cli\s+--version\s+['"]?([0-9]+\.[0-9]+\.[0-9]+)['"]?/g,
    ]
    const cargoPatterns = [
      /\bwasm-bindgen\s*=\s*(?:"=([0-9]+\.[0-9]+\.[0-9]+)"|\{[^}]*version\s*=\s*"=([0-9]+\.[0-9]+\.[0-9]+)")/g,
      /\bwasm-bindgen-cli\s+--version\s+['"]?([0-9]+\.[0-9]+\.[0-9]+)['"]?/g,
    ]
    const mdPatterns = [
      /\bwasm-bindgen(?:-cli)?`?\s+(?:--version\s+)?['"]?([0-9]+\.[0-9]+\.[0-9]+)['"]?/g,
      /\bwasm-bindgen@([0-9]+\.[0-9]+\.[0-9]+)/g,
    ]

    for (const file of files) {
      if (/^\.github\/workflows\/[^/]+\.ya?ml$/.test(file)) {
        scanPatterns(root, file, workflowPatterns, pin, errors)
      } else if (file.startsWith('scripts/') && file !== 'scripts/check-pins.mjs') {
        scanPatterns(root, file, scriptPatterns, pin, errors)
      } else if (/^crates\/(?:.*\/)?Cargo\.toml$/.test(file)) {
        scanPatterns(root, file, cargoPatterns, pin, errors)
      } else if (file.endsWith('.md') && file !== 'CHANGELOG.md' && !file.startsWith('tests/stress/samples/') && !file.startsWith('tests/agent-eval/')) {
        scanPatterns(root, file, mdPatterns, pin, errors)
      }
    }
  }

  // 2. App version alignment across the five release files (docs/internals/releasing.md).
  const pkg = readJsonVersion(root, 'package.json', errors)
  const expected = pkg?.version
  if (pkg && !expected) {
    errors.push('package.json: missing "version" field.')
  }

  if (expected) {
    const tauriConf = readJsonVersion(root, 'src-tauri/tauri.conf.json', errors)
    if (tauriConf && tauriConf.version !== expected) {
      const line = findLine(readFileSync(join(root, 'src-tauri/tauri.conf.json'), 'utf8'), /"version"\s*:/)
      errors.push(`src-tauri/tauri.conf.json:${line}: app version ${tauriConf.version} does not match package.json (${expected}). Keep all release version files aligned.`)
    }

    const pkgLock = readJsonVersion(root, 'package-lock.json', errors)
    if (pkgLock) {
      const lockText = readFileSync(join(root, 'package-lock.json'), 'utf8')
      if (pkgLock.version !== expected) {
        const line = findLine(lockText, /"version"\s*:/)
        errors.push(`package-lock.json:${line}: app version ${pkgLock.version} does not match package.json (${expected}). Keep all release version files aligned.`)
      }
      const rootPkgVersion = pkgLock.packages?.['']?.version
      if (rootPkgVersion !== expected) {
        errors.push(`package-lock.json: packages[""].version (${rootPkgVersion}) does not match package.json (${expected}). Keep all release version files aligned.`)
      }
    }

    const cargoToml = readCargoPackageVersion(root, 'src-tauri/Cargo.toml', errors)
    if (cargoToml && cargoToml.version !== expected) {
      errors.push(`src-tauri/Cargo.toml:${cargoToml.line}: app version ${cargoToml.version} does not match package.json (${expected}). Keep all release version files aligned.`)
    }

    const cargoLock = readCargoLockVersion(root, 'src-tauri/Cargo.lock', 'writan', errors)
    if (cargoLock && cargoLock.version !== expected) {
      errors.push(`src-tauri/Cargo.lock:${cargoLock.line}: app version ${cargoLock.version} does not match package.json (${expected}). Keep all release version files aligned.`)
    }
  }

  return errors
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = checkPins()
  if (errors.length) {
    for (const err of errors) console.error(err)
    process.exitCode = 1
  }
}
