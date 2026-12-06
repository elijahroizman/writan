// Shared PATH executable lookup for wasm32 C toolchain binaries (clang, llvm-ar) across
// Linux, macOS, and Windows (supporting versioned names like clang-18 and Windows PATHEXT).
import { accessSync, constants, existsSync, readdirSync, statSync } from 'node:fs'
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
