// Checks every tracked Markdown file's relative links (and heading anchors) and every backticked
// repo path in process, internal and test docs. Dead links and renamed paths mislead people and
// agents without breaking a build. Pages in docs/ also have to be in their index, and in paragraphs
// short enough to read: both went wrong before.

import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync } from 'node:fs'
import { join, posix, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const REPO_ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)))

const REPO_PATH_PREFIXES = [
  'src/',
  'scripts/',
  'crates/',
  'tests/',
  'docs/',
  'worker/',
  'src-tauri/',
  '.github/',
]

// Gitignored build/generated directories named in docs; absent in a clean checkout.
const GENERATED_PATHS = new Set([
  'src/engine/wasm',
  'src/lib/pdf/wasm',
  'src/collab/wasm',
  'src-tauri/target/release/bundle',
  'tests/stress/perf/generated',
])

/** The index that lists the pages of each folder. */
const INDEXES = { 'docs/user': 'docs/user/README.md', 'docs/internals': 'docs/README.md' }
/** The most words in a paragraph, list item or table row of a page in docs/. */
export const MOST_WORDS = 120

/** The paragraphs, list items and table rows of a page, each with the line it starts on. */
export function blocksOf(lines) {
  const blocks = []
  let open = null
  lines.forEach((line, i) => {
    if (!line.trim() || /^#{1,6}\s/.test(line)) open = null
    else if (!open || /^\s*(?:[-*+]|\d+\.)\s|^\s*\|/.test(line)) blocks.push((open = { line: i + 1, text: line }))
    else open.text += ` ${line}`
  })
  return blocks
}

function isSkippedMd(file) {
  return file === 'CHANGELOG.md' || file.startsWith('tests/stress/samples/')
}

function isPathCheckedDoc(file) {
  return (
    file === 'AGENTS.md' ||
    file === 'CONTRIBUTING.md' ||
    /^docs\/internals\/[^/]+\.md$/.test(file) ||
    /^tests\/(?:.*\/)?README\.md$/.test(file)
  )
}

function listTrackedMarkdown(root) {
  const raw = execFileSync('git', ['ls-files', '-z', '*.md'], { cwd: root, encoding: 'utf8' })
  return raw.split('\0').filter(Boolean)
}

function listRepoFiles(root) {
  const raw = execFileSync('git', ['ls-files', '-z', '--cached', '--others', '--exclude-standard'], {
    cwd: root,
    encoding: 'utf8',
  })
  return raw.split('\0').filter((f) => f && existsSync(join(root, f)))
}

function stripFencedBlocks(text) {
  const lines = text.split(/\r?\n/)
  let fence = null
  return lines.map((line) => {
    const open = line.match(/^\s{0,3}([`~]{3,})/)
    if (!fence && open) {
      fence = { char: open[1][0], len: open[1].length }
      return ''
    }
    if (fence) {
      const close = line.match(/^\s{0,3}([`~]{3,})\s*$/)
      if (close && close[1][0] === fence.char && close[1].length >= fence.len) fence = null
      return ''
    }
    return line
  })
}

export function slugifyHeading(text) {
  return text
    .replace(/`([^`]*)`/g, '$1')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*~]|__/g, '')
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .replace(/ /g, '-')
}

function collectHeadingSlugs(text) {
  const seen = new Map()
  const slugs = new Set()
  for (const line of stripFencedBlocks(text)) {
    const match = line.match(/^#{1,6}\s+(.+?)\s*#*\s*$/)
    if (!match) continue
    const base = slugifyHeading(match[1])
    const count = seen.get(base) ?? 0
    seen.set(base, count + 1)
    slugs.add(count === 0 ? base : `${base}-${count}`)
  }
  return slugs
}

function decodeSafe(str) {
  try {
    return decodeURIComponent(str)
  } catch {
    return str
  }
}

export function checkDocs({ root = REPO_ROOT, tracked } = {}) {
  const files = (tracked ?? listRepoFiles(root)).map((f) => f.replaceAll('\\', '/'))
  const mdSource = tracked ? files.filter((f) => f.endsWith('.md')) : listTrackedMarkdown(root).map((f) => f.replaceAll('\\', '/'))
  const trackedSet = new Set(files)
  const trackedDirs = new Set()
  for (const file of files) {
    let dir = posix.dirname(file)
    while (dir && dir !== '.') {
      trackedDirs.add(dir)
      dir = posix.dirname(dir)
    }
  }

  const textCache = new Map()
  const readText = (relPath) => {
    if (!textCache.has(relPath)) {
      textCache.set(relPath, readFileSync(join(root, relPath), 'utf8'))
    }
    return textCache.get(relPath)
  }

  const slugCache = new Map()
  const getSlugs = (relPath) => {
    if (!slugCache.has(relPath)) slugCache.set(relPath, collectHeadingSlugs(readText(relPath)))
    return slugCache.get(relPath)
  }

  const errors = []
  const mdFiles = mdSource.filter((f) => !isSkippedMd(f) && existsSync(join(root, f)))

  for (const file of mdFiles) {
    const lines = stripFencedBlocks(readText(file))
    const dir = posix.dirname(file)
    const checkPaths = isPathCheckedDoc(file)

    const index = INDEXES[dir]
    if (index && file !== index && trackedSet.has(index)) {
      const target = posix.relative(posix.dirname(index), file)
      const shown = readText(index).replace(/<!--[^]*?-->/g, '')
      if (!new RegExp(`\\]\\(<?(?:\\./)?${target.replaceAll('.', '\\.')}(?:>?\\)|#)`).test(shown)) {
        errors.push(`${file}: not in ${index}. Add a line for it, or nobody finds it.`)
      }
    }
    if (index) {
      for (const block of blocksOf(lines)) {
        const words = block.text.replace(/\]\([^)]*\)/g, ']').split(/\s+/).filter((word) => word && word !== '|').length
        if (words > MOST_WORDS) errors.push(`${file}:${block.line}: ${words} words in one paragraph (at most ${MOST_WORDS}). Split it, or cut what the reader doesn't need.`)
      }
    }

    for (let i = 0; i < lines.length; i++) {
      const line = lines[i]
      if (!line) continue
      const lineNo = i + 1

      // 1. Relative Markdown links (outside inline code spans).
      const withoutCode = line.replace(/(`+)([^`]*?)\1/g, (m) => ' '.repeat(m.length))
      for (const m of withoutCode.matchAll(/!?\[[^\]]*\]\((?:<([^>]+)>|([^)\s]+))(?:\s+["'][^"']*["'])?\)/g)) {
        const target = (m[1] ?? m[2]).trim()
        if (!target || /^[a-z][a-z0-9+.-]*:/i.test(target)) continue

        const hashIdx = target.indexOf('#')
        const rawPath = hashIdx === -1 ? target : target.slice(0, hashIdx)
        const rawAnchor = hashIdx === -1 ? null : decodeSafe(target.slice(hashIdx + 1))

        if (!rawPath) {
          if (rawAnchor && !getSlugs(file).has(rawAnchor)) {
            errors.push(`${file}:${lineNo}: broken anchor "#${rawAnchor}". Update it to match a heading in ${file}.`)
          }
          continue
        }

        const decodedPath = decodeSafe(rawPath)
        const normalized = posix.normalize(dir === '.' ? decodedPath : posix.join(dir, decodedPath)).replace(/\/$/, '')
        const exists = normalized === '.' || trackedSet.has(normalized) || trackedDirs.has(normalized)
        if (!exists) {
          errors.push(`${file}:${lineNo}: broken link "${target}". Fix the target path or remove the dead link.`)
          continue
        }

        if (rawAnchor && trackedSet.has(normalized) && normalized.endsWith('.md')) {
          if (!getSlugs(normalized).has(rawAnchor)) {
            errors.push(`${file}:${lineNo}: broken anchor "#${rawAnchor}" in "${target}". Update it to match a heading in ${normalized}.`)
          }
        }
      }

      // 2. Backticked repo paths in process, internal and test docs.
      if (!checkPaths) continue
      for (const m of line.matchAll(/(`+)([^`]+?)\1/g)) {
        const code = m[2].trim()
        if (!REPO_PATH_PREFIXES.some((prefix) => code.startsWith(prefix))) continue
        const token = code.split(/\s+/)[0]
        if (/[*<>{}]|\.\.\.|…/.test(token)) continue
        const candidate = token
          .replace(/#.*$/, '')
          .replace(/:\d+(?:[:-]\d+)?$/, '')
          .replace(/\/$/, '')
        if (!trackedSet.has(candidate) && !trackedDirs.has(candidate) && !GENERATED_PATHS.has(candidate)) {
          errors.push(`${file}:${lineNo}: missing path \`${token}\`. Update the path or remove the stale reference.`)
        }
      }
    }
  }

  return errors
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const errors = checkDocs()
  if (errors.length) {
    for (const err of errors) console.error(err)
    process.exitCode = 1
  }
}
