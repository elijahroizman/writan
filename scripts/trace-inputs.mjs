// Loaded into each browser test with `node --import` (browser-results.mjs): records the
// repository's files the test's own process read, so its pass can be reused while they stay the same.
//
// It writes `{ files, unsafe }` to $WRITAN_TRACE when the test ends. `unsafe` says why a pass can't be
// reused: the test ran another program, or read something this can't follow.
import childProcess from 'node:child_process'
import fs from 'node:fs'
import module, { syncBuiltinESMExports } from 'node:module'
import { tmpdir } from 'node:os'
import { relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)))
const out = process.env.WRITAN_TRACE
const files = new Set()
const unsafe = new Set()
const outside = new Set()
const { existsSync, writeFileSync } = fs

const inside = (path, dir) => path === dir || path.startsWith(dir + sep)
function saw(target) {
  if (typeof target === 'number') return
  let path
  try {
    path = resolve(target instanceof URL ? fileURLToPath(target) : String(target))
  } catch {
    return
  }
  if (inside(path, ROOT)) {
    const rel = relative(ROOT, path).split(sep).join('/')
    // The packages are in the key of every result, and the build's files are followed by the server.
    if (rel.startsWith('node_modules')) return
    if (rel === 'dist' || rel.startsWith('dist/')) unsafe.add('reads the build itself')
    else files.add(rel)
  } else if (!inside(path, tmpdir()) && !inside(path, '/proc') && !inside(path, '/dev') && !path.includes(`${sep}ms-playwright`)) {
    outside.add(path)
  }
}

const READS = ['readFile', 'readFileSync', 'createReadStream', 'open', 'openSync', 'readdir', 'readdirSync', 'opendir', 'opendirSync', 'stat', 'statSync', 'lstat', 'lstatSync', 'existsSync', 'access', 'accessSync', 'copyFile', 'copyFileSync', 'cp', 'cpSync', 'realpathSync']
for (const target of [fs, fs.promises]) {
  for (const name of READS) {
    const real = target[name]
    if (typeof real !== 'function') continue
    const traced = function (path, ...rest) {
      saw(path)
      return real.call(this, path, ...rest)
    }
    target[name] = Object.assign(traced, real)
  }
}
for (const name of ['spawn', 'spawnSync', 'exec', 'execSync', 'execFile', 'execFileSync', 'fork']) {
  const real = childProcess[name]
  childProcess[name] = function (command, ...rest) {
    // Its own browser is the one every result's key already names.
    if (!String(command).includes('ms-playwright')) unsafe.add(`runs ${command}`)
    return real.call(this, command, ...rest)
  }
}
syncBuiltinESMExports()
module.registerHooks({
  load(url, context, next) {
    if (url.startsWith('file:')) saw(new URL(url.replace(/[?#].*$/, '')))
    return next(url, context)
  },
})

process.on('exit', () => {
  // Playwright looks at these to tell which system it's on. A path that isn't there says nothing.
  for (const path of outside) if (!['/etc/os-release', '/run/WSL'].includes(path) && existsSync(path)) unsafe.add(`reads ${path}`)
  if (out) writeFileSync(out, JSON.stringify({ files: [...files].sort(), unsafe: [...unsafe] }))
})
