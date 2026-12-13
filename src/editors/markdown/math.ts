// TeX math in Markdown, as Pandoc, GitHub and Obsidian read it: `$…$` and `\(…\)` in a line,
// `$$…$$` and `\[…\]` on lines of their own. Parsing stays here, DOM-free so the render worker can
// run it; each equation renders as an element holding its source in `data-tex`, which the preview
// fills with the math module's drawing (src/math/markdownMath.ts). Until then it shows the source.

import type { MarkdownIt, StateBlock, StateInline } from 'markdown-it'

const escapeHtml = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!)

/**
 * `$…$`: the opening `$` is followed by a non-space and the closing one follows a non-space and
 * isn't followed by a digit, so prices ("$5 and $10") stay text.
 */
function inlineDollar(state: StateInline, silent: boolean): boolean {
  const src = state.src
  const start = state.pos
  if (src.charCodeAt(start) !== 0x24 /* $ */ || src.charCodeAt(start + 1) === 0x24) return false
  const first = src[start + 1]
  if (!first || /\s/.test(first)) return false
  // The next unescaped dollar closes it, if it can: otherwise this one is just a dollar sign
  // ("$5.00, but $x$" is a price, then an equation).
  let end = start + 1
  for (;;) {
    end = src.indexOf('$', end)
    if (end === -1 || end >= state.posMax) return false
    let slashes = 0
    for (let i = end - 1; src.charCodeAt(i) === 0x5c; i--) slashes++
    if (slashes % 2 === 0) break
    end++
  }
  // While markdown-it scans a link label, let it see the closing bracket. When it
  // tokenizes the label for real, posMax stops us from reading into the URL.
  if (silent && src.slice(start, end).includes(']')) return false
  if (/\s/.test(src[end - 1]) || /\d/.test(src[end + 1] ?? '')) return false
  if (!silent) {
    const token = state.push('math_inline', 'span', 0)
    token.content = src.slice(start + 1, end)
    token.markup = '$'
  }
  state.pos = end + 1
  return true
}

/** `\(…\)` in a line. */
function inlineParen(state: StateInline, silent: boolean): boolean {
  const src = state.src
  const start = state.pos
  if (!src.startsWith('\\(', start)) return false
  const end = src.indexOf('\\)', start + 2)
  if (end === -1 || end + 2 > state.posMax || (silent && src.slice(start, end).includes(']'))) return false
  if (!silent) {
    const token = state.push('math_inline', 'span', 0)
    token.content = src.slice(start + 2, end)
    token.markup = '\\('
  }
  state.pos = end + 2
  return true
}

/** `$$…$$` or `\[…\]`, opening a line and closing at the end of the same or a later one. */
function blockMath(state: StateBlock, startLine: number, endLine: number, silent: boolean): boolean {
  let pos = state.bMarks[startLine] + state.tShift[startLine]
  const max = state.eMarks[startLine]
  // Indented four spaces is code.
  if (state.sCount[startLine] - state.blkIndent >= 4) return false
  const line = state.src.slice(pos, max)
  const open = line.startsWith('$$') ? '$$' : line.startsWith('\\[') ? '\\[' : null
  if (!open) return false
  const close = open === '$$' ? '$$' : '\\]'
  pos += 2
  let content: string
  let next = startLine
  const rest = state.src.slice(pos, max)
  const sameLine = rest.trimEnd().endsWith(close) && rest.trimEnd().length >= close.length
  if (sameLine) {
    content = rest.trimEnd().slice(0, -close.length)
  } else {
    const lines = [rest]
    let found = false
    while (++next < endLine) {
      const s = state.bMarks[next] + state.tShift[next]
      const e = state.eMarks[next]
      // A blank line or less indentation than the block ends it without a close.
      if (state.sCount[next] < state.blkIndent || state.isEmpty(next)) break
      const text = state.src.slice(s, e).trimEnd()
      if (text.endsWith(close)) {
        lines.push(text.slice(0, -close.length))
        found = true
        break
      }
      lines.push(text)
    }
    if (!found) return false
    content = lines.join('\n')
  }
  if (silent) return true
  const token = state.push('math_block', 'div', 0)
  token.block = true
  token.content = content.trim()
  token.markup = open
  token.map = [startLine, next + 1]
  state.line = next + 1
  return true
}

/** Adds TeX math to a markdown-it instance. */
export function mathPlugin(md: MarkdownIt) {
  md.inline.ruler.before('escape', 'math_paren', inlineParen)
  md.inline.ruler.after('escape', 'math_inline', inlineDollar)
  md.block.ruler.before('fence', 'math_block', blockMath, { alt: ['paragraph', 'reference', 'blockquote', 'list'] })
  md.renderer.rules.math_inline = (tokens, i) => {
    const tex = tokens[i].content
    return `<span class="math" data-tex="${escapeHtml(tex)}">${escapeHtml(`$${tex}$`)}</span>`
  }
  md.renderer.rules.math_block = (tokens, i) => {
    const tex = tokens[i].content
    return `<div class="math-display" data-tex="${escapeHtml(tex)}">${escapeHtml(`$$${tex}$$`)}</div>\n`
  }
}
