// Keep DOM offsets for the current preview and query only. A larger note can still
// be searched, but don't retain its index between searches.
const MAX_CHARS = 2_000_000
const MAX_RUNS = 100_000
const BLOCK = /^(ADDRESS|ARTICLE|ASIDE|BLOCKQUOTE|BR|DD|DETAILS|DIV|DL|DT|FIGCAPTION|FIGURE|FOOTER|H[1-6]|HEADER|HR|LI|MAIN|NAV|OL|P|PRE|SECTION|SUMMARY|TABLE|TD|TH|TR|UL)$/

export type FindAction = 'query' | 'next' | 'prev' | 'count'

interface Run {
  start: number
  node: Text
  offset: number
}

export function indexPreview(article: HTMLElement) {
  const chunks: string[] = []
  let length = 0
  const runs: Run[] = []
  function append(node: Text, offset: number, value: string) {
    if (!value) return
    runs.push({ start: length, node, offset })
    chunks.push(value)
    length += value.length
  }

  function boundary() {
    chunks.push('\n')
    length++
  }

  // Keep inline markup searchable as a phrase. A block boundary cannot occur
  // in the single-line Find input. Collapse prose whitespace but keep code verbatim.
  function visit(node: Node, pre: boolean) {
    if (node instanceof Text) {
      const value = node.data
      let offset = 0
      if (!pre) {
        for (const space of value.matchAll(/^[ \t\r\n\f]+|[\t\r\n\f][ \t\r\n\f]*| [ \t\r\n\f]+/g)) {
          append(node, offset, value.slice(offset, space.index))
          const last = chunks.at(-1)
          if (last && !last.endsWith('\n') && !last.endsWith(' ')) append(node, space.index, ' ')
          offset = space.index + space[0].length
        }
      }
      append(node, offset, value.slice(offset))
      return
    }
    // Drawn equations are SVG images. Only the source of a failed equation is text.
    if (!(node instanceof HTMLElement) || node.hidden) return
    if (node.hasAttribute('style') && (node.style.display === 'none' || node.style.visibility === 'hidden')) return
    const block = BLOCK.test(node.tagName)
    if (block) boundary()
    if (node instanceof HTMLDetailsElement && !node.open) {
      const summary = node.querySelector(':scope > summary')
      if (summary) visit(summary, pre)
    } else {
      for (let child = node.firstChild; child; child = child.nextSibling) visit(child, pre || node.tagName === 'PRE')
    }
    if (block) boundary()
  }
  visit(article, false)
  const text = chunks.join('')

  function point(at: number) {
    let lo = 0
    let hi = runs.length
    while (lo + 1 < hi) {
      const mid = (lo + hi) >>> 1
      if (runs[mid].start <= at) lo = mid
      else hi = mid
    }
    const run = runs[lo]
    return { node: run.node, offset: run.offset + at - run.start }
  }

  let lastQuery = ''
  let starts: number[] = []
  return {
    cacheable: text.length <= MAX_CHARS && runs.length <= MAX_RUNS,
    search(query: string, action: FindAction) {
      if (query !== lastQuery) {
        // Match on the original string so case folding never shifts a DOM offset.
        const pattern = new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'giu')
        starts = []
        for (const match of text.matchAll(pattern)) starts.push(match.index)
        lastQuery = query
      }
      const count = starts.length
      let current = 0
      const selection = window.getSelection()
      if (!count || !selection) return { count, current }

      // Locate the selection even after an edit inserted matches before it.
      const inPreview = selection.rangeCount && article.contains(selection.anchorNode)
      if (inPreview && !selection.isCollapsed) {
        const range = selection.getRangeAt(0)
        let hi = count
        while (current < hi) {
          const mid = (current + hi) >>> 1
          const { node, offset } = point(starts[mid])
          if (range.comparePoint(node, offset) < 0) current = mid + 1
          else hi = mid
        }
        if (action === 'next' && current < count) {
          const start = point(starts[current])
          if (range.startContainer === start.node && range.startOffset === start.offset) current++
        }
      }
      if (action === 'prev') current--
      current = (current + count) % count
      if (action !== 'count') {
        const start = point(starts[current])
        const end = point(starts[current] + query.length - 1)
        if (!inPreview) preserveFindCaret()
        selection.setBaseAndExtent(start.node, start.offset, end.node, end.offset + 1)
        const range = selection.getRangeAt(0)
        const rect = range.getBoundingClientRect()
        const scroller = start.node.parentElement?.closest('pre, table')
        if (scroller) {
          const box = scroller.getBoundingClientRect()
          if (rect.left < box.left || rect.right > box.right) scroller.scrollLeft += rect.left - box.left - 16
        }
        const preview = article.parentElement!
        const bounds = preview.getBoundingClientRect()
        if (rect.top < bounds.top || rect.bottom > bounds.bottom) {
          preview.scrollTop += rect.top - bounds.top - bounds.height / 2
        }
      }
      return { count, current }
    },
  }
}

// The browser has one selection. Selecting the preview leaves Find focused but
// takes its caret, so put it back before the next edit, keeping Enter for navigation.
function preserveFindCaret() {
  const input = document.activeElement
  if (!(input instanceof HTMLInputElement) || !input.closest('.find-bar')) return
  const start = input.selectionStart
  const end = input.selectionEnd
  const controller = new AbortController()
  const options = { signal: controller.signal }
  const restore = (event: Event) => {
    if (event instanceof KeyboardEvent && ['Shift', 'Enter', 'Escape'].includes(event.key)) return
    controller.abort()
    input.setSelectionRange(start, end)
  }
  input.addEventListener('keydown', restore, options)
  input.addEventListener('paste', restore, options)
  input.addEventListener('compositionstart', restore, options)
  input.addEventListener('blur', () => controller.abort(), options)
  input.addEventListener('pointerdown', () => controller.abort(), options)
}
