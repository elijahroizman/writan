// Which files of two builds are the same code, so perf-compare.mjs can skip comparing a scenario
// that ran nothing a pull request changed.
//
// Vite puts a hash of a file's content in its name, and in every file that names it, so changing
// one engine renames files all over the build. Here a file is known by its name without the hash,
// both as its own name and where other files mention it. A mentioned file that did change is still
// found, because the page that uses it loads it too.
import { createHash } from 'node:crypto'
import { existsSync, readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

const TEXT = /\.(?:js|css|html)$/
/** A hashed file name in code: after a quote, a slash or a bracket. */
const MENTION = /(?<=[/"'`(])[\w.@-]+-[\w-]{8}\.\w+/g
const unhashed = (name) => name.replace(/-[\w-]{8}(\.\w+)$/, '$1')
const base = (path) => path.slice(path.lastIndexOf('/') + 1)
const sha = (content) => createHash('sha256').update(content).digest('hex')

/** The build's files by path: what each is known by, and a digest of what it does. */
function digests(dir) {
  // The engine's id is a hash of its source (engine-id.mjs). It only says whether two people can
  // edit together, so on its own it doesn't make the file that has it other code.
  const idFile = join(dir, 'frontend-kit/src/engine/wasm/engine-id.json')
  const engine = existsSync(idFile) ? JSON.parse(readFileSync(idFile, 'utf8')).engine : null
  const files = readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => {
      const path = join(e.parentPath, e.name).slice(dir.length).replaceAll('\\', '/').replace(/^\/*/, '/')
      const raw = readFileSync(join(dir, path))
      if (!TEXT.test(path)) return { path, digest: sha(raw) }
      const text = raw.toString('utf8')
      return { path, text: engine ? text.replaceAll(engine, 'ENGINE') : text }
    })
  const hashed = new Map(files.map((f) => [base(f.path), f]))
  const rename = (text, name) => text.replace(MENTION, (word) => (hashed.has(word) ? name(word) : word))
  // Files that differ only in their hash are also known by their content, with the names in it
  // left without hashes, so one can't stand in for another.
  const count = new Map()
  for (const f of files) count.set(unhashed(f.path), (count.get(unhashed(f.path)) ?? 0) + 1)
  for (const f of files) {
    f.name = unhashed(f.path)
    if (count.get(f.name) > 1) f.name += `#${f.digest ?? sha(rename(f.text, unhashed))}`
  }
  for (const f of files) f.digest ??= sha(rename(f.text, (word) => base(hashed.get(word).name)))
  return new Map(files.map((f) => [f.path, { name: f.name, digest: f.digest }]))
}

/** A build's code: its files, the ones behind a URL path, and whether it has a file that is the same code. */
export function codeOf(dir) {
  const files = digests(dir)
  const named = new Map()
  for (const { name, digest } of files.values()) {
    // Two of one name that still aren't the same can't be told apart, so neither matches.
    named.set(name, named.has(name) && named.get(name) !== digest ? 'unclear' : digest)
  }
  return {
    files: [...files.values()],
    /** What the build answers a URL path with, or null when the path can't be read. */
    at(url) {
      let path
      try {
        path = decodeURIComponent(url.replace(/[?#].*$/, ''))
      } catch {
        return null
      }
      const file = files.get(path)
      if (file) return [file]
      // Vite's preview answers a path that isn't a file with the app's page. That there's no such
      // file counts too, since the other build may have it.
      const page = files.get('/index.html')
      return page ? (path === '/' ? [page] : [page, { name: unhashed(path), digest: 'missing' }]) : null
    },
    has: ({ name, digest }) => digest !== 'unclear' && (named.get(name) ?? 'missing') === digest,
  }
}

/** Returns whether what this build answers a URL path with is the same code in main's build. */
export function sameCode(mainDir, thisDir) {
  const main = codeOf(mainDir)
  const here = codeOf(thisDir)
  return (url) => here.at(url)?.every((file) => main.has(file)) ?? false
}
