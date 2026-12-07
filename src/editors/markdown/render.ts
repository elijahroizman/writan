import DOMPurify from 'dompurify'
import type { Heading, MarkdownBlock } from './renderCore'
import { clearHighlightCache, renderMarkdownCore, slugify, splitFrontmatter } from './renderCore'
import type { WorkerRenderResponse } from './render.worker'

export type { Heading, MarkdownBlock }
export { slugify, splitFrontmatter }

export interface MarkdownRenderPayload {
  blocks: MarkdownBlock[]
  headings: Heading[]
  minHeadingLevel: number
}

export interface MountedBlock {
  rawHtml: string
  line: number | null
  nodes: ChildNode[]
}

const PURIFY_CONFIG = {
  ADD_ATTR: ['data-line', 'target'],
  // Inline <script>/<style>/forms and image maps from untrusted files never run or bypass link handling.
  FORBID_TAGS: ['style', 'form', 'map', 'area'],
}

const MAX_SANITIZE_ENTRIES = 2048
const MAX_SANITIZE_CHARS = 8_000_000
const sanitizeCache = new Map<string, string>()
let sanitizeCacheChars = 0

/** Sanitize one block's HTML with DOMPurify, memoized by rawHtml across edits and line shifts. */
function sanitizeBlockInternal(rawHtml: string, preconfigured: boolean): string {
  const cached = sanitizeCache.get(rawHtml)
  if (cached !== undefined) {
    sanitizeCache.delete(rawHtml)
    sanitizeCache.set(rawHtml, cached)
    return cached
  }
  const clean = preconfigured ? DOMPurify.sanitize(rawHtml) : DOMPurify.sanitize(rawHtml, PURIFY_CONFIG)
  if (rawHtml.length + clean.length <= MAX_SANITIZE_CHARS / 2) {
    sanitizeCache.set(rawHtml, clean)
    sanitizeCacheChars += rawHtml.length + clean.length
    while (sanitizeCache.size > MAX_SANITIZE_ENTRIES || sanitizeCacheChars > MAX_SANITIZE_CHARS) {
      const oldest = sanitizeCache.entries().next().value
      if (!oldest) break
      sanitizeCache.delete(oldest[0])
      sanitizeCacheChars -= oldest[0].length + oldest[1].length
    }
  }
  return clean
}

export function sanitizeBlockHtml(rawHtml: string): string {
  return sanitizeBlockInternal(rawHtml, false)
}

function applyBlockLine(nodes: readonly ChildNode[], line: number | null) {
  const value = line === null ? null : String(line)
  for (const node of nodes) {
    if (node instanceof HTMLElement) {
      if (value === null) {
        if (node.hasAttribute('data-line')) node.removeAttribute('data-line')
      } else if (node.dataset.line !== value) {
        node.dataset.line = value
      }
    }
  }
}

/**
 * Incrementally patch `<article>` DOM using prefix/suffix block matching.
 * Unchanged blocks keep their exact DOM nodes (preserving resolved `<img>` Blob URLs and avoiding
 * DOMPurify/layout churn), updating only `data-line` when preceding lines shifted.
 */
export function patchMarkdownArticle(
  article: HTMLElement,
  prev: readonly MountedBlock[],
  next: readonly MarkdownBlock[],
): { mounted: MountedBlock[]; contentChanged: boolean; addedElements: HTMLElement[] } {
  const oldLen = prev.length
  const newLen = next.length

  let start = 0
  while (start < oldLen && start < newLen && prev[start].rawHtml === next[start].rawHtml) {
    start++
  }

  let oldEnd = oldLen
  let newEnd = newLen
  while (oldEnd > start && newEnd > start && prev[oldEnd - 1].rawHtml === next[newEnd - 1].rawHtml) {
    oldEnd--
    newEnd--
  }

  // Update `data-line` on matched prefix and suffix blocks without touching DOM structure.
  const mounted: MountedBlock[] = new Array(newLen)
  for (let i = 0; i < start; i++) {
    const existing = prev[i]
    const targetLine = next[i].line
    if (existing.line !== targetLine) {
      applyBlockLine(existing.nodes, targetLine)
      mounted[i] = { rawHtml: existing.rawHtml, line: targetLine, nodes: existing.nodes }
    } else {
      mounted[i] = existing
    }
  }

  const suffixCount = oldLen - oldEnd
  for (let s = 0; s < suffixCount; s++) {
    const existing = prev[oldEnd + s]
    const targetIdx = newEnd + s
    const targetLine = next[targetIdx].line
    if (existing.line !== targetLine) {
      applyBlockLine(existing.nodes, targetLine)
      mounted[targetIdx] = { rawHtml: existing.rawHtml, line: targetLine, nodes: existing.nodes }
    } else {
      mounted[targetIdx] = existing
    }
  }

  const contentChanged = start < oldEnd || start < newEnd
  const addedElements: HTMLElement[] = []
  if (!contentChanged) {
    return { mounted, contentChanged: false, addedElements }
  }

  // Find the first live DOM node in the unchanged suffix to insert new middle blocks before it.
  let beforeNode: ChildNode | null = null
  for (let i = oldEnd; i < oldLen; i++) {
    const first = prev[i].nodes[0]
    if (first && first.parentNode === article) {
      beforeNode = first
      break
    }
  }

  // Remove replaced/deleted middle nodes.
  for (let i = start; i < oldEnd; i++) {
    for (const node of prev[i].nodes) {
      if (node.parentNode === article) article.removeChild(node)
    }
  }

  // Build and insert only the changed/new middle blocks.
  if (start < newEnd) {
    const tpl = document.createElement('template')
    const frag = document.createDocumentFragment()
    const batchConfig = newEnd - start > 1
    if (batchConfig) DOMPurify.setConfig(PURIFY_CONFIG)
    try {
      for (let i = start; i < newEnd; i++) {
        const block = next[i]
        tpl.innerHTML = sanitizeBlockInternal(block.rawHtml, batchConfig)
        const nodes = Array.from(tpl.content.childNodes)
        applyBlockLine(nodes, block.line)
        for (const node of nodes) {
          if (node instanceof HTMLElement) addedElements.push(node)
        }
        frag.appendChild(tpl.content)
        mounted[i] = { rawHtml: block.rawHtml, line: block.line, nodes }
      }
    } finally {
      if (batchConfig) DOMPurify.clearConfig()
    }
    article.insertBefore(frag, beforeNode)
  }

  return { mounted, contentChanged: true, addedElements }
}

// ── Lazy Web Worker for parsing and highlighting large documents off the main thread.

/**
 * Documents up to this many characters render on the main thread, on first mount and on edits:
 * markdown-it and highlight.js take a few milliseconds for them, less than starting the worker
 * (its own copy of both libraries) and copying the text and result across. MarkdownEditor sends a
 * shorter note's edits to the worker too once a render of it is slow (a large code block).
 */
export const SYNC_RENDER_LIMIT = 20_000
/** The worker shuts down after this long without a request, so a session of small notes doesn't keep it. */
const WORKER_IDLE_MS = 30_000

let worker: Worker | null = null
let workerBroken = false
let workerIdleTimer: ReturnType<typeof setTimeout> | undefined
let nextRequestId = 0
const pending = new Map<number, { resolve: (res: MarkdownRenderPayload) => void; source: string }>()
let retainCount = 0

function stopWorker() {
  clearTimeout(workerIdleTimer)
  workerIdleTimer = undefined
  if (worker) {
    worker.terminate()
    worker = null
  }
}

function scheduleWorkerIdle() {
  clearTimeout(workerIdleTimer)
  workerIdleTimer = setTimeout(() => {
    if (!pending.size) stopWorker()
  }, WORKER_IDLE_MS)
}

function failWorker() {
  workerBroken = true
  stopWorker()
  const inflight = [...pending.values()]
  pending.clear()
  for (const job of inflight) job.resolve(renderMarkdownBlocksSync(job.source))
}

function getWorker(): Worker | null {
  if (workerBroken || typeof Worker === 'undefined') return null
  if (!worker) {
    try {
      worker = new Worker(new URL('./render.worker.ts', import.meta.url), { type: 'module' })
      worker.onmessage = (event: MessageEvent<WorkerRenderResponse>) => {
        const { id, blocks, headings, minHeadingLevel } = event.data
        const job = pending.get(id)
        if (!job) return
        pending.delete(id)
        if (!pending.size) scheduleWorkerIdle()
        job.resolve({ blocks, headings, minHeadingLevel })
      }
      worker.onerror = () => failWorker()
      worker.onmessageerror = () => failWorker()
    } catch {
      workerBroken = true
      worker = null
    }
  }
  return worker
}

/** Parse and highlight Markdown in a background Web Worker, falling back to sync if unavailable. */
export function renderMarkdownAsync(source: string): Promise<MarkdownRenderPayload> {
  const w = getWorker()
  if (!w) return Promise.resolve(renderMarkdownBlocksSync(source))
  clearTimeout(workerIdleTimer)
  const id = ++nextRequestId
  return new Promise((resolve) => {
    pending.set(id, { resolve, source })
    try {
      w.postMessage({ id, source })
    } catch {
      failWorker()
    }
  })
}

/**
 * Held by each open Markdown editor. When the last one closes, the worker stops and the
 * highlight and sanitize caches (up to 12 MB of strings) are emptied.
 */
export function retainMarkdownRenderer(): () => void {
  retainCount++
  let released = false
  return () => {
    if (released) return
    released = true
    if (--retainCount > 0) return
    stopWorker()
    // Nothing is left to apply these results; dropping them lets their promises be collected.
    pending.clear()
    sanitizeCache.clear()
    sanitizeCacheChars = 0
    clearHighlightCache()
  }
}

export function renderMarkdownBlocksSync(source: string): MarkdownRenderPayload {
  const { blocks, headings, minHeadingLevel } = renderMarkdownCore(source)
  return { blocks, headings, minHeadingLevel }
}

/** Synchronous full-HTML renderer (used by VersionPreview and print fallback). */
export function renderMarkdown(source: string): { html: string; headings: Heading[]; minHeadingLevel: number; frontmatter: Record<string, unknown> | null } {
  const { blocks, headings, minHeadingLevel, frontmatter } = renderMarkdownCore(source)
  const batchConfig = blocks.length > 1
  if (batchConfig) DOMPurify.setConfig(PURIFY_CONFIG)
  let html: string
  try {
    html = blocks.map((b) => sanitizeBlockInternal(b.rawHtml, batchConfig)).join('')
  } finally {
    if (batchConfig) DOMPurify.clearConfig()
  }
  return { html, headings, minHeadingLevel, frontmatter }
}
