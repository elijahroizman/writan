// Pure, DOM-free Markdown parsing, YAML front-matter extraction, and syntax highlighting.
// Safe to run inside a Web Worker or synchronously on the main thread.

import hljs from 'highlight.js/lib/common'
import MarkdownIt, { type Env } from 'markdown-it'
import anchor from 'markdown-it-anchor'
// @ts-expect-error: no bundled types
import taskLists from 'markdown-it-task-lists'
import { parse as parseYaml } from 'yaml'
import { mathPlugin } from './math'

const escapeHtml = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!)

export interface Heading {
  level: number
  text: string
  slug: string
  line: number
}

/** One top-level rendered Markdown block, without `data-line` baked in so line shifts keep rawHtml stable. */
export interface MarkdownBlock {
  line: number | null
  rawHtml: string
  standaloneParagraph?: boolean
}

export interface MarkdownCoreResult {
  blocks: MarkdownBlock[]
  headings: Heading[]
  minHeadingLevel: number
  frontmatter: Record<string, unknown> | null
}

export const slugify = (s: string) =>
  s
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{N}\s-]/gu, '')
    .replace(/\s+/g, '-')

const MAX_HIGHLIGHT_ENTRIES = 512
const MAX_HIGHLIGHT_CHARS = 4_000_000
const highlightCache = new Map<string, string>()
let highlightCacheChars = 0

/** Empties the highlight cache once no Markdown editor is open. */
export function clearHighlightCache() {
  highlightCache.clear()
  highlightCacheChars = 0
}

function highlightCode(code: string, lang: string): string {
  if (lang && hljs.getLanguage(lang)) {
    const key = `${lang}\0${code}`
    const cached = highlightCache.get(key)
    if (cached !== undefined) {
      highlightCache.delete(key)
      highlightCache.set(key, cached)
      return cached
    }
    try {
      const html = `<pre class="hljs"><code>${hljs.highlight(code, { language: lang, ignoreIllegals: true }).value}</code></pre>`
      if (html.length <= MAX_HIGHLIGHT_CHARS / 2) {
        highlightCache.set(key, html)
        highlightCacheChars += key.length + html.length
        while (highlightCache.size > MAX_HIGHLIGHT_ENTRIES || highlightCacheChars > MAX_HIGHLIGHT_CHARS) {
          const oldest = highlightCache.entries().next().value
          if (!oldest) break
          highlightCache.delete(oldest[0])
          highlightCacheChars -= oldest[0].length + oldest[1].length
        }
      }
      return html
    } catch {
      /* fall through */
    }
  }
  return `<pre class="hljs"><code>${escapeHtml(code)}</code></pre>`
}

const md = new MarkdownIt({
  html: true,
  linkify: true,
  typographer: true,
  highlight: highlightCode,
})
  .use(anchor, { slugify })
  .use(taskLists, { enabled: false, label: true })
  .use(mathPlugin)

const FRONTMATTER = /^---[ \t]*\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/

/**
 * Split off a YAML front-matter block (Agent Skills, Jekyll, Obsidian…). The block is replaced
 * by blank lines so line numbers in the rest of the document stay the same.
 */
export function splitFrontmatter(source: string): { data: Record<string, unknown> | null; body: string } {
  const match = FRONTMATTER.exec(source)
  if (!match) return { data: null, body: source }
  try {
    const data = parseYaml(match[1])
    if (!data || typeof data !== 'object' || Array.isArray(data)) return { data: null, body: source }
    return { data: data as Record<string, unknown>, body: '\n'.repeat(match[0].split('\n').length - 1) + source.slice(match[0].length) }
  } catch {
    return { data: null, body: source }
  }
}

function humanize(key: string) {
  const spaced = key.replace(/[-_]+/g, ' ').replace(/([a-z])([A-Z])/g, '$1 $2')
  return spaced.charAt(0).toUpperCase() + spaced.slice(1)
}

function renderValue(value: unknown, depth = 0): string {
  if (value === null || value === undefined || value === '') return '<span class="fm-empty">—</span>'
  if (typeof value === 'boolean') return `<span class="fm-chip">${value ? 'Yes' : 'No'}</span>`
  if (value instanceof Date) return escapeHtml(value.toISOString().slice(0, 10))
  if (Array.isArray(value)) {
    if (value.every((v) => typeof v !== 'object' || v === null)) return value.map((v) => `<span class="fm-chip">${escapeHtml(String(v))}</span>`).join(' ')
    return value.map((v) => `<div class="fm-item">${renderValue(v, depth + 1)}</div>`).join('')
  }
  if (typeof value === 'object') {
    if (depth > 2) return `<code>${escapeHtml(JSON.stringify(value))}</code>`
    return `<table class="fm-nested"><tbody>${Object.entries(value as Record<string, unknown>)
      .map(([k, v]) => `<tr><th>${escapeHtml(humanize(k))}</th><td>${renderValue(v, depth + 1)}</td></tr>`)
      .join('')}</tbody></table>`
  }
  return escapeHtml(String(value)).replace(/\n/g, '<br>')
}

/** Front matter as a properties table; Agent Skills (name + description) lead with a Skill row. */
function renderFrontmatter(data: Record<string, unknown>): string {
  const isSkill = typeof data.name === 'string' && typeof data.description === 'string'
  const entries = isSkill
    ? [['Skill', data.name] as const, ...Object.entries(data).filter(([k]) => k !== 'name').map(([k, v]) => [humanize(k), v] as const)]
    : Object.entries(data).map(([k, v]) => [humanize(k), v] as const)
  const title = isSkill ? '' : `<div class="fm-title"><span class="fm-kind">Properties</span></div>`
  const rows = entries.map(([k, v]) => `<tr><th>${escapeHtml(k)}</th><td>${renderValue(v)}</td></tr>`).join('')
  return `<section class="frontmatter">${title}<table><tbody>${rows}</tbody></table></section>`
}

const VOID_TAGS = new Set(['area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'param', 'source', 'track', 'wbr'])
const TAG_NAME_RE = /^[a-zA-Z][\w:-]*/

/** Net open-tag balance change for a raw `html_block` so split `<details>...</details>` stays grouped. */
function htmlBlockBalanceDelta(html: string): number {
  let delta = 0
  let i = 0
  while (i < html.length) {
    const lt = html.indexOf('<', i)
    if (lt === -1) break
    if (html.startsWith('<!--', lt)) {
      const end = html.indexOf('-->', lt + 4)
      i = end === -1 ? html.length : end + 3
      continue
    }
    if (html.startsWith('<![CDATA[', lt)) {
      const end = html.indexOf(']]>', lt + 9)
      i = end === -1 ? html.length : end + 3
      continue
    }
    const next = html[lt + 1]
    if (next === '!' || next === '?') {
      const end = html.indexOf('>', lt + 2)
      i = end === -1 ? html.length : end + 1
      continue
    }
    if (next === '/') {
      const m = TAG_NAME_RE.exec(html.slice(lt + 2))
      if (m) {
        let j = lt + 2 + m[0].length
        while (j < html.length && /\s/.test(html[j])) j++
        if (html[j] === '>') {
          delta--
          i = j + 1
          continue
        }
      }
      i = lt + 2
      continue
    }
    const m = TAG_NAME_RE.exec(html.slice(lt + 1))
    if (!m) {
      i = lt + 1
      continue
    }
    const tag = m[0].toLowerCase()
    let j = lt + 1 + m[0].length
    const boundary = html[j]
    if (boundary && !/[\s/>]/.test(boundary)) {
      i = lt + 1
      continue
    }
    // Scan attributes per HTML5 rules: `<`/`>` in quoted values and `/` in unquoted values never split or self-close a tag.
    let quote: string | null = null
    let afterEq = false
    let inUnquotedValue = false
    let selfClosing = false
    let closed = false
    const isAsciiWs = (c: string) => c === ' ' || c === '\t' || c === '\n' || c === '\f' || c === '\r'
    while (j < html.length) {
      const ch = html[j]
      if (quote) {
        if (ch === quote) quote = null
      } else if (ch === '>') {
        closed = true
        j++
        break
      } else if (inUnquotedValue) {
        if (isAsciiWs(ch)) inUnquotedValue = false
      } else if (afterEq) {
        if (ch === '"' || ch === "'") {
          quote = ch
          afterEq = false
          selfClosing = false
        } else if (!isAsciiWs(ch)) {
          inUnquotedValue = true
          afterEq = false
          selfClosing = false
        }
      } else if (ch === '=') {
        afterEq = true
        selfClosing = false
      } else if (ch === '/') {
        selfClosing = true
      } else if (!isAsciiWs(ch)) {
        selfClosing = false
      }
      j++
    }
    if (closed && !selfClosing && !VOID_TAGS.has(tag)) {
      delta++
    }
    i = closed ? j : lt + 1
  }
  return delta
}

/** Parse and render Markdown into independent top-level blocks (merging unbalanced raw HTML spans). */
export function renderMarkdownCore(source: string): MarkdownCoreResult {
  const env: Env = {}
  const { data: frontmatter, body } = splitFrontmatter(source)
  const tokens = md.parse(body, env)
  const headings: Heading[] = []
  let minHeadingLevel = 6
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i]
    if (token.type === 'heading_open') {
      const inline = tokens[i + 1]
      let text = inline?.content ?? ''
      if (inline?.children?.length) {
        text = ''
        for (const c of inline.children) text += c.content
      }
      const level = Number(token.tag.slice(1))
      if (level < minHeadingLevel) minHeadingLevel = level
      headings.push({
        level,
        text,
        slug: String(token.attrGet('id') ?? slugify(text)),
        line: token.map?.[0] ?? 0,
      })
    }
  }

  const blocks: MarkdownBlock[] = []
  if (frontmatter) {
    blocks.push({ line: 0, rawHtml: renderFrontmatter(frontmatter) })
  }

  let i = 0
  while (i < tokens.length) {
    const start = i
    let mdDepth = 0
    let htmlDepth = 0
    let line: number | null = null
    while (i < tokens.length) {
      const tok = tokens[i]
      if (line === null && tok.map && tok.nesting !== -1 && tok.level === 0) {
        line = tok.map[0]
      }
      mdDepth += tok.nesting
      if (tok.type === 'html_block') {
        htmlDepth = Math.max(0, htmlDepth + htmlBlockBalanceDelta(tok.content))
      }
      i++
      if (mdDepth <= 0 && htmlDepth === 0) break
    }
    const rawHtml = md.renderer.render(tokens.slice(start, i), md.options, env)
    if (rawHtml) {
      const block: MarkdownBlock = { line, rawHtml }
      // Only a single top-level paragraph can be reparsed without its neighbours. A reference
      // definition elsewhere affects inline links, and editing invalid YAML can make it valid.
      const first = tokens[start]
      if (!env.references && !source.startsWith('---') && first.type === 'paragraph_open' && i === start + 3 &&
          first.map && first.map[1] === first.map[0] + 1) {
        block.standaloneParagraph = true
      }
      blocks.push(block)
    }
  }

  return { blocks, headings, minHeadingLevel: headings.length ? minHeadingLevel : 1, frontmatter }
}
