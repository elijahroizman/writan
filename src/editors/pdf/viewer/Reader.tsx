// Reflowed reading view for text-layer PDFs on an upright phone: turns each page's extracted
// layout fragments into clean, readable headings and paragraphs at comfortable phone type size,
// with inline Find highlights and page navigation.

import { BookOpenText } from 'lucide-react'
import { forwardRef, memo, useEffect, useImperativeHandle, useMemo, useRef, useState } from 'react'
import { Priority } from '../engine/client'
import type { LayoutFragment, LayoutSpan, PageInfo, PageLayout } from '../engine/protocol'
import type { DocStore } from '../engine/store'

export interface ReaderHandle {
  goTo(index: number): void
}

interface ReaderProps {
  store: DocStore
  pages: PageInfo[]
  awake: boolean
  currentPage: number
  /** Remembers scroll position across rotation and Read/Fit switches. */
  positionKey?: string
  findQuery: string
  /** Active match as [pageIndex, matchIndexOnPage], if any. */
  currentMatch?: [number, number]
  onPageChange(index: number): void
  onOpenLink?(url: string): void
  /** Called once the first page's layout is inspected: reports whether visible text exists. */
  onTextLayer?(hasText: boolean): void
  /** Shows the PDF's pages as printed instead: offered on the line that names this view. */
  onShowPages?(): void
}

const readerPositions = new Map<string, { page: number; frac: number }>()

type BlockKind = 'h1' | 'h2' | 'p' | 'li'

interface SpanRun {
  text: string
  bold: boolean
  italic: boolean
  link?: string
}

interface ReaderBlock {
  kind: BlockKind
  size: number
  spans: SpanRun[]
}

interface Line {
  x: number
  y: number
  w: number
  h: number
  baseline: number
  size: number
  rtl: boolean
  spans: LayoutSpan[]
  text: string
}

function mergeLineText(frags: LayoutFragment[]): Line {
  const sorted = [...frags].sort((a, b) => a.x - b.x)
  const spans: LayoutSpan[] = []
  let x0 = Infinity
  let y0 = Infinity
  let x1 = -Infinity
  let y1 = -Infinity
  let maxH = 0
  let weightedSize = 0
  let charTotal = 0
  let lastRight = -Infinity
  for (const f of sorted) {
    x0 = Math.min(x0, f.x)
    y0 = Math.min(y0, f.y)
    x1 = Math.max(x1, f.x + f.w)
    y1 = Math.max(y1, f.y + f.h)
    maxH = Math.max(maxH, f.h)
    const needSpace = lastRight > -Infinity && f.x - lastRight > f.size * 0.2
    for (let i = 0; i < f.spans.length; i++) {
      const s = f.spans[i]
      const text = i === 0 && needSpace && spans.length && !/\s$/.test(spans[spans.length - 1].text) && !/^\s/.test(s.text) ? ` ${s.text}` : s.text
      spans.push({ ...s, text })
      const n = s.text.trim().length
      weightedSize += s.size * n
      charTotal += n
    }
    lastRight = Math.max(lastRight, f.x + f.w)
  }
  const size = charTotal ? weightedSize / charTotal : sorted[0]?.size ?? 11
  const text = spans.map((s) => s.text).join('').trim()
  return { x: x0, y: y0, w: x1 - x0, h: Math.max(maxH, y1 - y0), baseline: sorted[0].baseline, size, rtl: sorted[0].rtl, spans, text }
}

/** True when the page has real visible text (not a scan with only an invisible OCR layer). */
export function hasVisibleText(layout: PageLayout): boolean {
  let chars = 0
  for (const f of layout.fragments) {
    if (f.invisible) continue
    for (const s of f.spans) chars += s.text.replace(/\s+/g, '').length
    if (chars >= 12) return true
  }
  return false
}

const BULLET_RE = /^(?:[•·‣▪▫◦●○–—-]\s+|\d+[.)]\s+(?=\S))/

/** Reconstructs readable headings, list items and paragraphs from a PDF page's fragments. */
export function buildBlocks(layout: PageLayout): ReaderBlock[] {
  const visible = layout.fragments.filter((f) => !f.invisible && f.spans.some((s) => s.text.trim()))
  if (!visible.length) return []

  // Group fragments onto visual lines by baseline proximity.
  const ordered = [...visible].sort((a, b) => a.baseline - b.baseline || a.x - b.x)
  const rawLines: LayoutFragment[][] = []
  for (const f of ordered) {
    const prev = rawLines[rawLines.length - 1]
    if (prev) {
      const ref = prev[0]
      const tol = Math.min(ref.size, f.size) * 0.45
      if (Math.abs(f.baseline - ref.baseline) <= Math.max(tol, 2)) {
        prev.push(f)
        continue
      }
    }
    rawLines.push([f])
  }

  const lines = rawLines.map(mergeLineText).filter((l) => l.text.length > 0)
  if (!lines.length) return []

  // Estimate body font size by weighted median of character counts.
  const buckets = new Map<number, number>()
  let totalChars = 0
  for (const l of lines) {
    const key = Math.round(l.size * 2) / 2
    const n = l.text.length
    buckets.set(key, (buckets.get(key) ?? 0) + n)
    totalChars += n
  }
  const sortedBuckets = [...buckets.entries()].sort((a, b) => a[0] - b[0])
  let seen = 0
  let bodySize = 11
  for (const [sz, count] of sortedBuckets) {
    seen += count
    if (seen >= totalChars / 2) {
      bodySize = sz
      break
    }
  }
  bodySize = Math.max(7, Math.min(18, bodySize))

  const maxLineWidth = Math.max(...lines.map((l) => l.w), layout.width * 0.5)
  const isAllBold = (l: Line) => l.spans.every((s) => !s.text.trim() || s.bold)
  const toRuns = (spans: LayoutSpan[]): SpanRun[] => {
    const out: SpanRun[] = []
    for (const s of spans) {
      if (!s.text) continue
      const prev = out[out.length - 1]
      if (prev && prev.bold === s.bold && prev.italic === s.italic && prev.link === s.link) prev.text += s.text
      else out.push({ text: s.text, bold: s.bold, italic: s.italic, link: s.link })
    }
    return out
  }

  const classify = (l: Line): BlockKind => {
    if (l.size >= bodySize * 1.32) return 'h1'
    if (l.size >= bodySize * 1.12 && isAllBold(l)) return 'h2'
    if (isAllBold(l) && l.text.length <= 80 && !/[.,;:]$/.test(l.text)) return 'h2'
    if (BULLET_RE.test(l.text) && !isAllBold(l)) return 'li'
    return 'p'
  }

  const blocks: ReaderBlock[] = []
  let prevLine: Line | null = null

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    const kind = classify(line)
    const prevBlock = blocks[blocks.length - 1]

    const gap = prevLine ? line.y - (prevLine.y + prevLine.h) : Infinity
    const lineH = prevLine ? Math.max(prevLine.h, prevLine.size * 1.15) : line.size * 1.15
    const sameIndent = prevLine ? Math.abs(line.x - prevLine.x) < bodySize * 1.5 : false
    const sameSize = prevLine ? Math.abs(line.size - prevLine.size) <= Math.max(1, bodySize * 0.12) : false
    const prevFilled = prevLine ? prevLine.w >= maxLineWidth * 0.62 : false
    const canJoin =
      prevBlock &&
      prevLine &&
      ((kind === 'p' && (prevBlock.kind === 'p' || prevBlock.kind === 'li')) || (kind === 'h1' && prevBlock.kind === 'h1')) &&
      gap >= -lineH * 0.3 &&
      gap < lineH * 0.85 &&
      sameSize &&
      (sameIndent || (prevBlock.kind === 'li' && line.x >= prevLine.x)) &&
      (prevFilled || kind === 'h1')

    if (canJoin && prevBlock) {
      const runs = toRuns(line.spans)
      const last = prevBlock.spans[prevBlock.spans.length - 1]
      const first = runs[0]
      if (last && first) {
        // Rejoin a word hyphenated at the end of a wrapped line.
        if (/[A-Za-z]-$/.test(last.text) && /^[a-z]/.test(first.text)) {
          last.text = last.text.slice(0, -1)
        } else if (!/\s$/.test(last.text) && !/^\s/.test(first.text)) {
          last.text += ' '
        }
      }
      for (const r of runs) {
        const tail = prevBlock.spans[prevBlock.spans.length - 1]
        if (tail && tail.bold === r.bold && tail.italic === r.italic && tail.link === r.link) tail.text += r.text
        else prevBlock.spans.push(r)
      }
    } else {
      const runs = toRuns(line.spans)
      if (runs.length) {
        runs[0] = { ...runs[0], text: runs[0].text.trimStart() }
        blocks.push({ kind, size: line.size / bodySize, spans: runs })
      }
    }
    prevLine = line
  }

  return blocks
}

/** Renders `text` with case-insensitive `query` hits highlighted, advancing `counter.n` per match. */
function highlightText(text: string, query: string, activeIdx: number, counter: { n: number }) {
  if (!query) return text
  const lower = text.toLowerCase()
  const q = query.toLowerCase()
  const out: React.ReactNode[] = []
  let pos = 0
  let idx = lower.indexOf(q, pos)
  if (idx === -1) return text
  while (idx !== -1) {
    if (idx > pos) out.push(text.slice(pos, idx))
    const hit = counter.n++
    const current = hit === activeIdx
    out.push(
      <mark key={hit} className={`pdf-reader-hit${current ? ' current' : ''}`} data-current={current ? '' : undefined}>
        {text.slice(idx, idx + q.length)}
      </mark>,
    )
    pos = idx + q.length
    idx = lower.indexOf(q, pos)
  }
  if (pos < text.length) out.push(text.slice(pos))
  return out
}

const ReaderPage = memo(function ReaderPage({
  store,
  page,
  index,
  showDivider,
  findQuery,
  activeHit,
  onOpenLink,
  onLayout,
}: {
  store: DocStore
  page: PageInfo
  index: number
  showDivider: boolean
  findQuery: string
  activeHit: number
  onOpenLink?: (url: string) => void
  onLayout?: (index: number, hasText: boolean) => void
}) {
  const [blocks, setBlocks] = useState<ReaderBlock[] | null>(null)
  const onLayoutRef = useRef(onLayout)
  onLayoutRef.current = onLayout

  useEffect(() => {
    let live = true
    const job = new AbortController()
    void store.engine
      .call('layout', [page.key, false], { priority: Priority.text, signal: job.signal })
      .then((layout) => {
        if (!live) return
        const hasText = hasVisibleText(layout)
        onLayoutRef.current?.(index, hasText)
        setBlocks(buildBlocks(layout))
      })
      .catch(() => {
        if (!live) return
        onLayoutRef.current?.(index, false)
        setBlocks([])
      })
    return () => {
      live = false
      job.abort()
    }
  }, [store, page.key, page.rotation, index])

  const rendered = useMemo(() => {
    if (!blocks) return null
    const query = findQuery.trim()
    const counter = { n: 0 }
    return blocks.map((b, bi) => {
      const content = b.spans.map((s, si) => {
        const inner = highlightText(s.text, query, activeHit, counter)
        const cls = [s.bold && 'b', s.italic && 'i'].filter(Boolean).join(' ') || undefined
        if (s.link) {
          return (
            <a
              key={si}
              href={s.link}
              className={cls}
              onClick={(e) => {
                e.preventDefault()
                onOpenLink?.(s.link!)
              }}
            >
              {inner}
            </a>
          )
        }
        return cls ? (
          <span key={si} className={cls}>
            {inner}
          </span>
        ) : (
          <span key={si}>{inner}</span>
        )
      })
      if (b.kind === 'h1') return <h1 key={bi}>{content}</h1>
      if (b.kind === 'h2') return <h2 key={bi}>{content}</h2>
      if (b.kind === 'li') return <p key={bi} className="pdf-reader-li">{content}</p>
      return <p key={bi}>{content}</p>
    })
  }, [blocks, findQuery, activeHit, onOpenLink])

  return (
    <section className="pdf-reader-page" data-page-index={index}>
      {showDivider && <div className="pdf-reader-break" aria-label={`Page ${index + 1}`}><span>Page {index + 1}</span></div>}
      {blocks === null ? (
        <div className="pdf-reader-loading" aria-hidden="true" />
      ) : blocks.length === 0 ? (
        <p className="pdf-reader-empty">Page {index + 1} has no selectable text. Switch to Page View to see the original page.</p>
      ) : (
        rendered
      )}
    </section>
  )
})

export const PdfReader = forwardRef<ReaderHandle, ReaderProps>(function PdfReader(
  { store, pages, awake, currentPage, positionKey, findQuery, currentMatch, onPageChange, onOpenLink, onTextLayer, onShowPages },
  ref,
) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const onPageChangeRef = useRef(onPageChange)
  onPageChangeRef.current = onPageChange
  const reportedRef = useRef(false)
  const [textMap, setTextMap] = useState<Record<number, boolean>>({})
  const restoredRef = useRef(false)
  const savedPos = useRef(positionKey ? readerPositions.get(positionKey) : undefined)

  useImperativeHandle(
    ref,
    () => ({
      goTo(index: number) {
        const el = scrollRef.current?.querySelector<HTMLElement>(`[data-page-index="${index}"]`)
        if (el) el.scrollIntoView({ block: 'start' })
      },
    }),
    [],
  )

  // Restore reading position after returning from Fit/annotation or after blocks load.
  const initialPage = useRef(currentPage)
  useEffect(() => {
    if (restoredRef.current) return
    const sc = scrollRef.current
    if (!sc) return
    const saved = savedPos.current
    if (saved && saved.page === initialPage.current) {
      if (textMap[saved.page] === undefined) return
      restoredRef.current = true
      const el = sc.querySelector<HTMLElement>(`[data-page-index="${saved.page}"]`)
      if (el) sc.scrollTop = el.offsetTop + saved.frac * el.offsetHeight
      return
    }
    if (initialPage.current > 0) {
      if (textMap[initialPage.current] === undefined) return
      restoredRef.current = true
      const el = sc.querySelector<HTMLElement>(`[data-page-index="${initialPage.current}"]`)
      if (el) el.scrollIntoView({ block: 'start' })
    } else if (textMap[0] !== undefined) {
      restoredRef.current = true
    }
  }, [textMap])

  // Track which page and scroll fraction are at the top of the reader viewport, and keep the
  // reading position steady across orientation or panel-width changes.
  useEffect(() => {
    const sc = scrollRef.current
    if (!sc) return
    let frame = 0
    let lastPos = { page: initialPage.current, frac: 0 }
    let lastWidth = sc.clientWidth
    const measurePos = () => {
      const top = sc.scrollTop
      const sections = sc.querySelectorAll<HTMLElement>('.pdf-reader-page')
      let best = 0
      let bestEl: HTMLElement | null = null
      for (const s of sections) {
        if (s.offsetTop <= top + 48) {
          best = Number(s.dataset.pageIndex ?? 0)
          bestEl = s
        } else break
      }
      const frac = bestEl && bestEl.offsetHeight > 0 ? Math.max(0, Math.min(1, (top - bestEl.offsetTop) / bestEl.offsetHeight)) : 0
      lastPos = { page: best, frac }
      if (positionKey) readerPositions.set(positionKey, lastPos)
      if (pages.length > 1) onPageChangeRef.current(best)
    }
    const update = () => {
      frame = 0
      measurePos()
    }
    const onScroll = () => {
      frame ||= requestAnimationFrame(update)
    }
    const ro = new ResizeObserver(() => {
      if (!sc.clientWidth || sc.clientWidth === lastWidth) return
      lastWidth = sc.clientWidth
      if (lastPos.page === 0 && lastPos.frac <= 0.001) return
      const el = sc.querySelector<HTMLElement>(`[data-page-index="${lastPos.page}"]`)
      if (el) sc.scrollTop = el.offsetTop + lastPos.frac * el.offsetHeight
    })
    sc.addEventListener('scroll', onScroll, { passive: true })
    ro.observe(sc)
    return () => {
      cancelAnimationFrame(frame)
      sc.removeEventListener('scroll', onScroll)
      ro.disconnect()
    }
  }, [pages.length, positionKey])

  // Bring the active Find match comfortably into view at reading size.
  useEffect(() => {
    if (!findQuery.trim() || !currentMatch) return
    const sc = scrollRef.current
    if (!sc) return
    const frame = requestAnimationFrame(() => {
      const mark = sc.querySelector<HTMLElement>('.pdf-reader-hit.current')
      if (!mark) return
      const scRect = sc.getBoundingClientRect()
      const mRect = mark.getBoundingClientRect()
      const topPad = 24
      const bottomPad = Math.min(140, Math.max(48, scRect.height * 0.28))
      if (mRect.top < scRect.top + topPad || mRect.bottom > scRect.bottom - bottomPad) {
        sc.scrollTop += mRect.top - scRect.top - Math.max(36, (scRect.height - bottomPad) * 0.32)
      }
    })
    return () => cancelAnimationFrame(frame)
  }, [findQuery, currentMatch, textMap])

  const handleLayout = (idx: number, hasText: boolean) => {
    setTextMap((prev) => (prev[idx] === hasText ? prev : { ...prev, [idx]: hasText }))
    if (idx === 0 && !reportedRef.current) {
      reportedRef.current = true
      onTextLayer?.(hasText)
    }
  }

  return (
    <div ref={scrollRef} className="pdf-container pdf-reader" tabIndex={-1}>
      <article className="pdf-reader-body">
        {/* The text is reflowed, not the page as printed: this says so, and how to see the page. */}
        {onShowPages && (
          <div className="pdf-reader-mode">
            <span>
              <BookOpenText size={14} aria-hidden="true" />
              Reading View · {pages.length === 1 ? '1 page' : `${pages.length} pages`}
            </span>
            <button type="button" onClick={onShowPages}>
              Page View
            </button>
          </div>
        )}
        {awake &&
          pages.map((p, i) => (
            <ReaderPage
              key={p.key}
              store={store}
              page={p}
              index={i}
              showDivider={i > 0}
              findQuery={findQuery}
              activeHit={currentMatch && currentMatch[0] === i ? currentMatch[1] : -1}
              onOpenLink={onOpenLink}
              onLayout={handleLayout}
            />
          ))}
      </article>
    </div>
  )
})
