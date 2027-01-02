import { isolateHistory } from '@codemirror/commands'
import { markdown, markdownLanguage } from '@codemirror/lang-markdown'
import { ensureSyntaxTree, HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { openSearchPanel } from '@codemirror/search'
import type { Text } from '@codemirror/state'
import { Compartment, EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { tags } from '@lezer/highlight'
import { Copy, Printer } from 'lucide-react'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { EditorProps } from '../../App'
import { CanvasBar, FindBar, Workbench } from '../../components/Workbench'
import { inGroups, Section } from '../../components/ui'
import { Act, ActGrid, InspectorBlocks } from '../blocks'
import type { ViewMode } from '../../components/ViewSwitch'
import { nextView, useView, ViewSwitch } from '../../components/ViewSwitch'
import { baseCodeMirrorExtensions, focusReplace, markdownProse } from '../../lib/codemirror'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../../lib/editorFocus'
import { editPicture } from '../../lib/editPicture'
import { showFloatingMenu } from '../../lib/floatingMenu'
import { pictureItems } from '../../lib/pictureMenu'
import { kindFromPath } from '../../lib/kinds'
import { TextFile } from '../../lib/textcodec'
import { type PastedPicture, pastedPictures, savePastedPicture } from '../../lib/pastePicture'
import { usePictureDrops } from '../../lib/pictureDrops'
import * as platform from '../../lib/platform'
import { picturePath } from '../../lib/markdownPictures'
import { getEditor, registerEditor, useWorkspace } from '../../state/workspace'
import { documentReady } from '../../lib/analytics/documents'
import { schedulePrintCleanup } from '../../lib/print'
import { clearMarkdownMathCache, drawMath } from '../../math/markdownMath'
import { codeLanguages } from './languages'
import { type FindAction, indexPreview } from './previewFind'
import type { Heading, MarkdownBlock, MarkdownRenderPayload, MountedBlock } from './render'
import { patchMarkdownArticle, renderMarkdown, renderMarkdownAsync, renderMarkdownBlocksSync, retainMarkdownRenderer, SYNC_RENDER_LIMIT } from './render'
import './markdown.css'

const NEW_NOTE = '# Untitled\n\n'
/**
 * Two main-thread renders (parse and highlight) in a row slower than this send the note's later
 * edits to the worker: a short note with a large code block can take 10 to 15 ms to highlight
 * again. One slow render isn't enough: the first after startup runs on cold code.
 */
const SYNC_RENDER_BUDGET_MS = 8

/**
 * Read mode takes no typing. The hidden source keeps no focus and refuses keys, paste, cut, drop
 * and IME text, so nothing typed there can change the note out of sight.
 */
const READ_ONLY = [EditorState.readOnly.of(true), EditorView.editable.of(false)]

const highlight = HighlightStyle.define([
  { tag: tags.heading1, fontSize: '1.45em', fontWeight: '700' },
  { tag: tags.heading2, fontSize: '1.25em', fontWeight: '700' },
  { tag: tags.heading3, fontSize: '1.1em', fontWeight: '650' },
  { tag: [tags.heading4, tags.heading5, tags.heading6], fontWeight: '650' },
  { tag: tags.strong, fontWeight: '700' },
  { tag: tags.emphasis, fontStyle: 'italic' },
  { tag: tags.strikethrough, textDecoration: 'line-through' },
  { tag: [tags.link, tags.url], color: 'var(--accent)' },
  { tag: tags.monospace, fontFamily: 'var(--font-mono)', color: 'var(--md-code)' },
  { tag: [tags.processingInstruction, tags.meta, tags.contentSeparator], color: 'var(--fg-faint)' },
  { tag: tags.quote, color: 'var(--fg-muted)', fontStyle: 'italic' },
  { tag: [tags.keyword, tags.operator], color: 'var(--md-code-keyword)' },
  { tag: [tags.string, tags.special(tags.string)], color: 'var(--md-code-string)' },
  { tag: [tags.number, tags.bool, tags.atom], color: 'var(--md-code-number)' },
  { tag: tags.comment, color: 'var(--fg-muted)', fontStyle: 'italic' },
  { tag: [tags.function(tags.variableName), tags.propertyName], color: 'var(--md-code-name)' },
])

interface ImageCacheEntry {
  url: string
  len: number
  hash: number | null
  size?: number
  modifiedMs?: number
}

let printQueue: Promise<void> = Promise.resolve()

function isHiddenInLayout(el: HTMLElement, hasDetails: boolean): boolean {
  if (el.offsetParent === null) return true
  if (!hasDetails) return false
  let cur: HTMLElement | null = el
  while (cur) {
    const details: HTMLDetailsElement | null = cur.parentElement?.closest('details') ?? null
    if (!details) break
    if (!details.open) {
      const summary = details.querySelector(':scope > summary')
      if (!summary || !summary.contains(cur)) return true
    }
    cur = details
  }
  return false
}

function fnv1a(bytes: Uint8Array): number {
  let h = 2166136261
  for (let i = 0; i < bytes.length; i++) h = Math.imul(h ^ bytes[i], 16777619)
  return h
}

function headingsEqual(
  a: { headings: Heading[]; minHeadingLevel: number },
  b: { headings: Heading[]; minHeadingLevel: number },
): boolean {
  if (a.minHeadingLevel !== b.minHeadingLevel || a.headings.length !== b.headings.length) return false
  for (let i = 0; i < a.headings.length; i++) {
    const x = a.headings[i]
    const y = b.headings[i]
    if (x.level !== y.level || x.text !== y.text || x.slug !== y.slug || x.line !== y.line) return false
  }
  return true
}

// Blank lines on both sides and a plain opening letter keep this a paragraph, never a
// continuation of a list, heading, reference definition or another block. Keep large edits
// on the usual path so a paste doesn't pull a long worker render onto the main thread.
function renderEditedParagraph(doc: Text, number: number, mounted: MountedBlock[]): MarkdownBlock[] | null {
  const line = doc.line(number)
  if (line.length > 2048 || !/^[a-zA-Z]/.test(line.text)) return null
  if (number > 1 && doc.line(number - 1).length) return null
  if (number < doc.lines && doc.line(number + 1).length) return null
  const index = mounted.findIndex((block) => block.line === number - 1 && block.standaloneParagraph)
  if (index < 0) return null
  const { blocks } = renderMarkdownBlocksSync(line.text)
  if (blocks.length !== 1 || !blocks[0].standaloneParagraph) return null
  const next: MarkdownBlock[] = mounted.slice()
  next[index] = { ...blocks[0], line: number - 1 }
  return next
}

export default function MarkdownEditor({ tab, active }: EditorProps) {
  // Keyed on loadId so releasing tab.bytes from the workspace store never recreates TextFile.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const file = useMemo(() => new TextFile(tab.bytes, NEW_NOTE), [tab.loadId])
  const initial = file.text
  const [mode, setMode] = useView(tab)
  const access = useMemo(() => new Compartment(), [])
  /** The source lines Read mode showed when it was left, so the Edit view opens there. */
  const readingAt = useRef<{ top: number; bottom: number } | null>(null)
  /** The source line at the top of Edit source when it was left, so Read opens there. */
  const sourceAt = useRef<number | null>(null)
  const [outlineState, setOutlineState] = useState<{ headings: Heading[]; minHeadingLevel: number }>({ headings: [], minHeadingLevel: 1 })
  const [activeSlug, setActiveSlug] = useState<string | null>(null)
  const [findOpen, setFindOpen] = useState(false)
  const [findState, setFindState] = useState<{ count: number; current: number } | null>(null)
  const findOpenRef = useRef(findOpen)
  findOpenRef.current = findOpen
  const savedDoc = useRef<Text | null>(null)
  const viewRef = useRef<EditorView | null>(null)
  /** Where pictures opened in the Images editor start, and pasted ones go, kept up to date as the source changes. */
  const pictureSpots = useRef(new Set<{ pos: number }>())
  const sourceHost = useRef<HTMLDivElement>(null)
  const previewRef = useRef<HTMLDivElement>(null)
  const articleRef = useRef<HTMLElement>(null)
  const findQuery = useRef('')
  const leftOpen = useWorkspace((s) => (s.split?.includes(tab.id) ? !!s.splitPanels[tab.id]?.left : s.leftOpen.md))
  const markDirty = useWorkspace((s) => s.markDirty)
  const needsPreview = mode !== 'write' || leftOpen

  const modeRef = useRef(mode)
  modeRef.current = mode
  const needsPreviewRef = useRef(needsPreview)
  needsPreviewRef.current = needsPreview
  const tabPathRef = useRef(tab.path)
  tabPathRef.current = tab.path

  // Mounted block list for incremental prefix/suffix DOM patching into <article>.
  const mountedBlocksRef = useRef<MountedBlock[]>([])
  const renderedRevRef = useRef(-1)
  const editedLineRef = useRef<number | null>(null)
  const renderTimerRef = useRef(0)
  const renderEpochRef = useRef(0)
  /**
   * The running worker job's epoch, or 0. Only that job frees the slot, so a job left over from
   * an unmount (React Strict Mode) can't start another beside its replacement.
   */
  const renderInFlightRef = useRef(0)
  const queuedRenderRef = useRef(false)
  /** The length at which main-thread renders went over budget; 0 while they are fast. */
  const slowSyncLenRef = useRef(0)
  const slowSyncRunRef = useRef(0)
  const aliveRef = useRef(true)

  // Cached scroll/heading offsets rebuilt lazily after DOM patches, resizes, or image loads.
  const lineOffsetsRef = useRef<{ line: number; top: number }[]>([])
  const headingOffsetsRef = useRef<{ id: string; top: number }[]>([])
  const linesDirtyRef = useRef(true)
  const headingsDirtyRef = useRef(true)
  const measuredSize = useRef<DOMRect | null>(null)
  const scheduleLayout = useRef<() => void>(() => {})
  const findIndex = useRef<ReturnType<typeof indexPreview> | null>(null)

  const runFind = useCallback((query: string, action: FindAction = 'count') => {
    findQuery.current = query
    const article = articleRef.current
    if (!article || !query) {
      setFindState(null)
      return
    }
    const index = findIndex.current ?? indexPreview(article)
    if (index.cacheable) findIndex.current = index
    setFindState(index.search(query, action))
  }, [])

  const refreshFind = useCallback(() => {
    findIndex.current = null
    if (findOpenRef.current && findQuery.current) runFind(findQuery.current)
  }, [runFind])

  const invalidateLayout = useCallback(() => {
    linesDirtyRef.current = true
    headingsDirtyRef.current = true
    scheduleLayout.current()
  }, [])

  // Local image Blob URL cache: avoids re-reading and re-hashing unchanged files on every edit.
  const imageUrlsRef = useRef(new Map<string, ImageCacheEntry>())
  const failedImagesRef = useRef(new Set<string>())
  const imagePathReqRef = useRef(new Map<string, number>())
  const imageReqSeqRef = useRef(0)
  const imageGenerationRef = useRef(0)

  useEffect(() => {
    useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
  }, [tab.id, tab.loadId])

  const measureLines = useCallback(() => {
    const preview = previewRef.current
    const article = articleRef.current
    if (!preview || !article || preview.offsetParent === null) return false
    const previewTop = preview.getBoundingClientRect().top - preview.scrollTop
    const hasDetails = article.querySelector('details') !== null
    const lines: { line: number; top: number }[] = []
    for (const el of article.querySelectorAll<HTMLElement>('[data-line]')) {
      if (isHiddenInLayout(el, hasDetails)) continue
      const n = Number(el.dataset.line)
      if (!Number.isNaN(n)) lines.push({ line: n, top: el.getBoundingClientRect().top - previewTop })
    }
    lineOffsetsRef.current = lines
    linesDirtyRef.current = false
    return true
  }, [])

  /** Scrolls the preview so source line `line` (from 0) sits at its top. */
  const scrollPreviewToLine = useCallback(
    (line: number) => {
      const preview = previewRef.current
      if (!preview || preview.offsetParent === null) return
      if (linesDirtyRef.current && !measureLines()) return
      const lines = lineOffsetsRef.current
      let lo = 0
      let hi = lines.length - 1
      let idx = -1
      while (lo <= hi) {
        const mid = (lo + hi) >>> 1
        if (lines[mid].line <= line) {
          idx = mid
          lo = mid + 1
        } else {
          hi = mid - 1
        }
      }
      preview.scrollTop = idx >= 0 ? Math.max(0, lines[idx].top - 24) : 0
    },
    [measureLines],
  )
  /**
   * The source line Read mode opens at after Edit source. A long note's preview renders in the
   * worker after Read shows, so the line waits for that render.
   */
  const pendingPreviewLine = useRef<number | null>(null)

  const updateActiveHeading = useCallback(() => {
    const preview = previewRef.current
    const article = articleRef.current
    if (!preview || !article || preview.offsetParent === null) return
    if (headingsDirtyRef.current) {
      const previewTop = preview.getBoundingClientRect().top - preview.scrollTop
      const hasDetails = article.querySelector('details') !== null
      const headings = []
      for (const h of article.querySelectorAll<HTMLElement>('h1[id],h2[id],h3[id],h4[id],h5[id],h6[id]')) {
        if (!isHiddenInLayout(h, hasDetails)) headings.push({ id: h.id, top: h.getBoundingClientRect().top - previewTop })
      }
      headingOffsetsRef.current = headings
      headingsDirtyRef.current = false
      measuredSize.current = article.getBoundingClientRect()
    }
    const headings = headingOffsetsRef.current
    if (!headings.length) {
      setActiveSlug((prev) => (prev === null ? prev : null))
      return
    }
    const cutoff = preview.scrollTop + 80
    let lo = 0
    let hi = headings.length - 1
    let idx = -1
    while (lo <= hi) {
      const mid = (lo + hi) >>> 1
      if (headings[mid].top < cutoff) {
        idx = mid
        lo = mid + 1
      } else {
        hi = mid - 1
      }
    }
    const next = idx >= 0 ? headings[idx].id : null
    setActiveSlug((prev) => (prev === next ? prev : next))
  }, [])

  const syncLocalImages = useCallback((revalidate: boolean) => {
    const article = articleRef.current
    const tabPath = tabPathRef.current
    if (!article || !tabPath || tabPath.startsWith('browser:')) return
    const cache = imageUrlsRef.current
    const failed = failedImagesRef.current
    if (revalidate) failed.clear()
    const used = new Set<string>()
    const byPath = new Map<string, HTMLImageElement[]>()

    for (const img of article.querySelectorAll('img')) {
      const raw = img.dataset.writanSrc ?? img.getAttribute('src') ?? ''
      if (!raw || /^(https?:|data:|blob:)/i.test(raw)) continue
      img.dataset.writanSrc = raw
      const path = picturePath(raw, tabPath)
      // Only pictures: a document mustn't make the app read /dev/zero or a huge file.
      if (!path || !IMAGE_EXT.test(path)) {
        img.classList.add('missing')
        continue
      }
      used.add(path)
      let list = byPath.get(path)
      if (!list) {
        list = []
        byPath.set(path, list)
      }
      list.push(img)
    }

    // Revoke Blob URLs for images removed from the document.
    for (const [path, entry] of cache) {
      if (!used.has(path)) {
        URL.revokeObjectURL(entry.url)
        cache.delete(path)
      }
    }
    for (const path of [...failed]) {
      if (!used.has(path)) failed.delete(path)
    }
    for (const path of [...imagePathReqRef.current.keys()]) {
      if (!used.has(path)) imagePathReqRef.current.delete(path)
    }

    const gen = imageGenerationRef.current
    for (const [path, imgs] of byPath) {
      const cached = cache.get(path)
      if (cached) {
        for (const img of imgs) {
          img.classList.remove('missing')
          if (img.src !== cached.url) img.src = cached.url
        }
        if (!revalidate) continue
      } else if (!revalidate && failed.has(path)) {
        for (const img of imgs) {
          img.classList.add('missing')
          img.removeAttribute('src')
        }
        continue
      }

      const reqId = ++imageReqSeqRef.current
      imagePathReqRef.current.set(path, reqId)

      const liveMatchingImgs = () => {
        const curArticle = articleRef.current
        const curPath = tabPathRef.current
        if (!curArticle || !curPath || curPath.startsWith('browser:')) return [] as HTMLImageElement[]
        const out: HTMLImageElement[] = []
        for (const el of curArticle.querySelectorAll('img')) {
          const raw = el.dataset.writanSrc ?? el.getAttribute('src') ?? ''
          if (!raw || /^(https?:|data:|blob:)/i.test(raw)) continue
          if (picturePath(raw, curPath) === path) out.push(el)
        }
        return out
      }

      void (async () => {
        try {
          const stat = await platform.pathStat(path)
          if (!aliveRef.current || imageGenerationRef.current !== gen || imagePathReqRef.current.get(path) !== reqId) return
          if (stat) {
            if (!stat.exists) throw new Error('missing')
            const existing = cache.get(path)
            if (existing && existing.size === stat.size && existing.modifiedMs === stat.modifiedMs) {
              return
            }
          }
          const bytes = await platform.readFile(path)
          if (!aliveRef.current || imageGenerationRef.current !== gen || imagePathReqRef.current.get(path) !== reqId) return
          const existing = cache.get(path)
          // Skip byte-by-byte hashing when stat already gates revalidation; only hash on non-stat fallback.
          const h = !stat ? fnv1a(bytes) : null
          let url = existing?.url
          const unchanged =
            !!existing && existing.len === bytes.length && (h !== null && existing.hash !== null ? existing.hash === h : false)
          if (!unchanged) {
            if (existing) URL.revokeObjectURL(existing.url)
            url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: mimeFor(path) }))
          }
          cache.set(path, { url: url!, len: bytes.length, hash: h, size: stat?.size, modifiedMs: stat?.modifiedMs })
          failed.delete(path)
          for (const img of liveMatchingImgs()) {
            img.classList.remove('missing')
            if (img.src !== url) img.src = url!
          }
        } catch {
          if (!aliveRef.current || imageGenerationRef.current !== gen || imagePathReqRef.current.get(path) !== reqId) return
          const existing = cache.get(path)
          if (existing) {
            URL.revokeObjectURL(existing.url)
            cache.delete(path)
          }
          failed.add(path)
          for (const img of liveMatchingImgs()) {
            img.classList.add('missing')
            img.removeAttribute('src')
          }
        }
      })()
    }
  }, [])

  const applyRenderPayload = useCallback(
    (payload: MarkdownRenderPayload | Pick<MarkdownRenderPayload, 'blocks'>, rev: number) => {
      const article = articleRef.current
      if (article) {
        const result = patchMarkdownArticle(article, mountedBlocksRef.current, payload.blocks)
        mountedBlocksRef.current = result.mounted
        renderedRevRef.current = rev
        invalidateLayout()
        if (result.contentChanged) {
          refreshFind()
          syncLocalImages(false)
          // Equations are drawn once the math module is here; their height moves what follows.
          void drawMath(result.addedElements).then(
            (drew) => {
              if (drew && aliveRef.current) {
                invalidateLayout()
                refreshFind()
              }
            },
            () => {},
          )
        }
      }
      if ('headings' in payload) {
        const nextOutline = { headings: payload.headings, minHeadingLevel: payload.minHeadingLevel }
        setOutlineState((prev) => (headingsEqual(prev, nextOutline) ? prev : nextOutline))
      }
    },
    [syncLocalImages, invalidateLayout, refreshFind],
  )

  const runRender = useCallback(() => {
    if (!aliveRef.current || !needsPreviewRef.current) return
    const rev = file.revision
    const view = viewRef.current
    const editedLine = editedLineRef.current
    editedLineRef.current = null
    if (view && editedLine && !renderInFlightRef.current && !slowSyncLenRef.current) {
      const blocks = renderEditedParagraph(view.state.doc, editedLine, mountedBlocksRef.current)
      if (blocks) {
        applyRenderPayload({ blocks }, rev)
        return
      }
    }
    const length = view ? view.state.doc.length : initial.length
    // Try the main thread again once the note is much shorter than when it was too slow.
    if (slowSyncLenRef.current && length < slowSyncLenRef.current / 2) slowSyncLenRef.current = 0
    if (length <= SYNC_RENDER_LIMIT && !slowSyncLenRef.current) {
      // A worker result still on its way is for older text: drop it.
      renderEpochRef.current++
      queuedRenderRef.current = false
      const started = performance.now()
      const payload = renderMarkdownBlocksSync(view?.state.doc.toString() ?? initial)
      const slow = performance.now() - started > SYNC_RENDER_BUDGET_MS
      slowSyncRunRef.current = slow ? slowSyncRunRef.current + 1 : 0
      if (slowSyncRunRef.current >= 2) {
        slowSyncLenRef.current = Math.max(length, 1)
        slowSyncRunRef.current = 0
      }
      applyRenderPayload(payload, rev)
      return
    }
    // One worker job at a time: a busy worker renders only the newest text after its current job.
    if (renderInFlightRef.current) {
      queuedRenderRef.current = true
      return
    }
    const src = view?.state.doc.toString() ?? initial
    const epoch = ++renderEpochRef.current
    renderInFlightRef.current = epoch
    queuedRenderRef.current = false
    void renderMarkdownAsync(src).then((payload) => {
      if (!aliveRef.current || renderInFlightRef.current !== epoch) return
      renderInFlightRef.current = 0
      if (epoch === renderEpochRef.current) applyRenderPayload(payload, rev)
      if (queuedRenderRef.current && needsPreviewRef.current) {
        queuedRenderRef.current = false
        runRender()
      }
    })
  }, [applyRenderPayload, file, initial])

  const schedulePreview = useCallback(
    (delay?: number) => {
      if (!needsPreviewRef.current) return
      window.clearTimeout(renderTimerRef.current)
      const wait = delay ?? (modeRef.current === 'write' ? 600 : 60)
      if (wait <= 0) {
        runRender()
        return
      }
      renderTimerRef.current = window.setTimeout(runRender, wait)
    },
    [runRender],
  )
  const schedulePreviewRef = useRef(schedulePreview)
  schedulePreviewRef.current = schedulePreview

  // Lifecycle cleanup for timers and cached image Blob URLs.
  useEffect(() => {
    aliveRef.current = true
    const releaseRenderer = retainMarkdownRenderer()
    const cache = imageUrlsRef.current
    const failed = failedImagesRef.current
    return () => {
      aliveRef.current = false
      findIndex.current = null
      window.clearTimeout(renderTimerRef.current)
      clearMarkdownMathCache()
      renderEpochRef.current++
      renderInFlightRef.current = 0
      queuedRenderRef.current = false
      imageGenerationRef.current++
      for (const entry of cache.values()) URL.revokeObjectURL(entry.url)
      cache.clear()
      failed.clear()
      imagePathReqRef.current.clear()
      releaseRenderer()
    }
  }, [])

  // Initial render and catch-up when preview/outline becomes visible after hidden edits.
  useEffect(() => {
    if (!needsPreview) return
    if (renderedRevRef.current === file.revision) {
      // Re-resolve local images after a React Strict Mode cleanup cleared the Blob URL cache.
      if (mountedBlocksRef.current.length) syncLocalImages(false)
      return
    }
    schedulePreview(0)
  }, [needsPreview, file, initial, applyRenderPayload, schedulePreview, syncLocalImages])

  // Clear cached image URLs when Save As moves the file to a different folder.
  const prevPathRef = useRef(tab.path)
  useEffect(() => {
    if (prevPathRef.current === tab.path) return
    prevPathRef.current = tab.path
    imageGenerationRef.current++
    const cache = imageUrlsRef.current
    for (const entry of cache.values()) URL.revokeObjectURL(entry.url)
    cache.clear()
    failedImagesRef.current.clear()
    imagePathReqRef.current.clear()
    syncLocalImages(true)
  }, [tab.path, syncLocalImages])

  // Revalidate local images cheaply via stat when the user returns to the window.
  useEffect(() => {
    if (!active || mode === 'write' || !tab.path || tab.path.startsWith('browser:')) return
    const onFocus = () => syncLocalImages(true)
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [active, mode, tab.path, syncLocalImages])

  /** Keep the preview aligned with the editor in split view (RAF-throttled, O(log N) binary search). */
  const syncFrame = useRef(0)
  const syncPreviewToSource = useCallback(() => {
    if (syncFrame.current) return
    syncFrame.current = requestAnimationFrame(() => {
      syncFrame.current = 0
      const view = viewRef.current
      if (view) scrollPreviewToLine(sourceTopLine(view))
    })
  }, [scrollPreviewToLine])
  useEffect(() => () => cancelAnimationFrame(syncFrame.current), [])

  /** Saves pasted or dropped pictures near the note and links them where the caret was. An unsaved note is saved first. */
  const pastePictures = useCallback(
    async (view: EditorView, pasted: Promise<PastedPicture[]>, dropped = false) => {
      const { from, to } = view.state.selection.main
      const selected = view.state.sliceDoc(from, to)
      const start = { pos: from }
      const end = { pos: to }
      pictureSpots.current.add(start).add(end)
      try {
        const pictures = await pasted
        if (!pictures.length) return
        const notePath = () => useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.path
        if (!notePath()) {
          const ok = await platform.confirmDialog(`A picture is saved as a file near its note, so the note needs a place first.${dropped ? '' : ' If you cancel, the picture stays on the clipboard.'}`, {
            title: `Save this note to ${dropped ? 'add' : 'paste'} the picture`,
            okLabel: 'Save…',
            kind: 'info',
          })
          if (!ok || !(await useWorkspace.getState().save(tab.id))) return
        }
        let links: string[] = []
        let failure: unknown = null
        // Save As can move the note meanwhile: then the pictures are saved again near its new place.
        for (let path = notePath(), saved: typeof path = null; path && path !== saved; path = notePath()) {
          saved = path
          links = []
          failure = null
          try {
            for (const picture of pictures) links.push(`![](${await savePastedPicture(path, pictureAddresses(view.state), picture)})`)
          } catch (err) {
            failure = err
          }
        }
        // The tab may have closed while a slow computer saved the picture.
        if (links.length && viewRef.current === view) {
          const insert = links.join('\n')
          // Typed over while the picture was being saved: the link goes before the new text, not over it.
          if (view.state.sliceDoc(start.pos, end.pos) !== selected) end.pos = start.pos
          const { main } = view.state.selection
          const stayed = main.from === start.pos && main.to === end.pos
          view.dispatch({
            changes: { from: start.pos, to: end.pos, insert },
            selection: stayed ? { anchor: start.pos + insert.length } : undefined,
            scrollIntoView: stayed,
            userEvent: 'input.paste',
            // Its own undo step, never joined to typing just before it.
            annotations: isolateHistory.of('full'),
          })
        }
        if (failure) throw failure
      } catch (err) {
        await platform.showError(err instanceof Error ? err.message : String(err), dropped ? 'Couldn’t add the picture' : 'Couldn’t paste the picture')
      } finally {
        pictureSpots.current.delete(start)
        pictureSpots.current.delete(end)
      }
    },
    [tab.id],
  )

  // Pictures dropped on the source are linked where they're dropped. Without the app there are no files to write.
  usePictureDrops(
    () => sourceHost.current,
    (read, x, y) => {
      const view = viewRef.current
      if (!view) return
      view.dispatch({ selection: { anchor: view.posAtCoords({ x, y }, false) } })
      view.focus()
      const pictures = async () => Promise.all((await read()).map(async (f) => ({ bytes: new Uint8Array(await f.arrayBuffer()), type: f.type })))
      void pastePictures(view, pictures(), true)
    },
    platform.isTauri,
  )

  // CodeMirror lives as long as the tab; it's hidden rather than destroyed in preview mode.
  useEffect(() => {
    if (!sourceHost.current) return
    const view = new EditorView({
      parent: sourceHost.current,
      state: EditorState.create({
        doc: initial,
        extensions: [
          ...baseCodeMirrorExtensions('Start writing…', markdownProse),
          markdown({ base: markdownLanguage, codeLanguages }),
          syntaxHighlighting(highlight),
          access.of(modeRef.current === 'read' ? READ_ONLY : []),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) {
              for (const spot of pictureSpots.current) spot.pos = u.changes.mapPos(spot.pos, -1)
              // Track the whole burst since the last applied preview, not just its last key.
              let line = file.revision === renderedRevRef.current ? 0 : editedLineRef.current
              u.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
                if (line === null) return
                const old = u.startState.doc.lineAt(from)
                line = to <= old.to && inserted.lines === 1 && (!line || line === old.number) ? old.number : null
              })
              editedLineRef.current = line
              file.update(u.changes)
              const saved = savedDoc.current
              const isDirty = saved ? u.state.doc.length !== saved.length || !u.state.doc.eq(saved) : true
              markDirty(tab.id, isDirty)
              schedulePreviewRef.current()
            }
          }),
          EditorView.domEventHandlers({
            // Hidden in Read mode, where its own layout changes must not move the preview.
            scroll: () => {
              if (modeRef.current !== 'read') syncPreviewToSource()
            },
            paste: (e, view) => {
              const pasted = view.state.readOnly ? null : pastedPictures(e.clipboardData)
              if (!pasted) return false
              e.preventDefault()
              void pastePictures(view, pasted)
              return true
            },
          }),
        ],
      }),
    })
    savedDoc.current = view.state.doc
    viewRef.current = view
    documentReady(tab.id)
    return () => {
      view.destroy()
      viewRef.current = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Read mode focuses the preview, so the arrow keys and Page Down scroll it.
  useEffect(() => {
    if (!active) return
    const focus = mode === 'read' ? () => previewRef.current?.focus({ preventScroll: true }) : () => viewRef.current?.focus()
    if (canAutoFocusEditor()) focus()
    return registerActiveEditorFocus(focus)
  }, [active, mode])

  /** The first and last source lines in view in the preview, or null when it isn't laid out. */
  const previewLines = useCallback(() => {
    const preview = previewRef.current
    if (!preview || preview.offsetParent === null) return null
    if (linesDirtyRef.current && !measureLines()) return null
    const lines = lineOffsetsRef.current
    const lastAbove = (y: number) => {
      let lo = 0
      let hi = lines.length - 1
      let idx = -1
      while (lo <= hi) {
        const mid = (lo + hi) >>> 1
        if (lines[mid].top <= y) {
          idx = mid
          lo = mid + 1
        } else {
          hi = mid - 1
        }
      }
      return idx >= 0 ? lines[idx].line : 0
    }
    return { top: lastAbove(preview.scrollTop + 4), bottom: lastAbove(preview.scrollTop + preview.clientHeight) }
  }, [measureLines])

  const switchMode = useCallback(
    (next: ViewMode | 'cycle') => {
      if (modeRef.current === 'read') {
        // A render still on its way would land at this line, so that's where the reader is.
        const pending = pendingPreviewLine.current
        readingAt.current = pending === null ? previewLines() : { top: pending, bottom: pending }
      }
      if (modeRef.current === 'write' && viewRef.current) sourceAt.current = sourceTopLine(viewRef.current)
      setMode((m) => nextView(m, next))
    },
    [previewLines],
  )

  const shownMode = useRef(mode)
  useLayoutEffect(() => {
    const from = shownMode.current
    shownMode.current = mode
    const view = viewRef.current
    if (!view || from === mode) return
    // Each switch uses only the place saved as it left the view before.
    const reading = from === 'read' ? readingAt.current : null
    const line = from === 'write' ? sourceAt.current : null
    readingAt.current = null
    sourceAt.current = null
    pendingPreviewLine.current = null
    view.dispatch({ effects: access.reconfigure(mode === 'read' ? READ_ONLY : []) })
    if (mode === 'read') {
      if (view.hasFocus) previewRef.current?.focus({ preventScroll: true })
      if (line === null) return
      // The preview just got its width back, so measure it again.
      linesDirtyRef.current = true
      pendingPreviewLine.current = line
      if (renderedRevRef.current === file.revision) {
        scrollPreviewToLine(line)
        pendingPreviewLine.current = null
      }
      return
    }
    // From Read, open the source where the reader was, with the cursor there unless it already is.
    if (!reading) return
    const { doc, selection } = view.state
    const top = doc.line(Math.min(reading.top + 1, doc.lines)).from
    const head = doc.lineAt(selection.main.head).number - 1
    const keep = head >= reading.top && head <= reading.bottom
    view.dispatch({
      selection: keep ? undefined : { anchor: top },
      effects: EditorView.scrollIntoView(top, { y: 'start', yMargin: 24 }),
    })
  }, [mode, access, file, scrollPreviewToLine])

  // Patches, resizes and scrolling share one frame. Only scrolling needs line offsets.
  useEffect(() => {
    const preview = previewRef.current
    const article = articleRef.current
    if (!preview || !article || mode === 'write') return
    let frame = 0
    const schedule = () => {
      if (frame || (!leftOpen && pendingPreviewLine.current === null)) return
      frame = requestAnimationFrame(() => {
        frame = 0
        if (pendingPreviewLine.current !== null && renderedRevRef.current === file.revision) {
          scrollPreviewToLine(pendingPreviewLine.current)
          pendingPreviewLine.current = null
        }
        if (leftOpen) updateActiveHeading()
      })
    }
    scheduleLayout.current = schedule
    const onToggle = () => {
      refreshFind()
      invalidateLayout()
    }
    const ro = new ResizeObserver(([entry]) => {
      // ResizeObserver runs after rAF. A height-changing edit may already
      // have measured the new box in this frame.
      const size = entry.borderBoxSize?.[0]
      const measured = measuredSize.current
      if (size && measured && size.inlineSize === measured.width && size.blockSize === measured.height) return
      invalidateLayout()
    })
    ro.observe(article)
    preview.addEventListener('scroll', schedule, { passive: true })
    preview.addEventListener('load', invalidateLayout, true)
    preview.addEventListener('toggle', onToggle, true)
    invalidateLayout()
    return () => {
      ro.disconnect()
      preview.removeEventListener('scroll', schedule)
      preview.removeEventListener('load', invalidateLayout, true)
      preview.removeEventListener('toggle', onToggle, true)
      cancelAnimationFrame(frame)
      scheduleLayout.current = () => {}
      measuredSize.current = null
    }
  }, [mode, leftOpen, file, updateActiveHeading, scrollPreviewToLine, invalidateLayout, refreshFind])

  // Once the reader scrolls, a render still on its way leaves the preview where they put it.
  const stopPendingScroll = () => {
    pendingPreviewLine.current = null
  }

  const onPreviewClick = (e: React.MouseEvent) => {
    const link = (e.target as HTMLElement).closest('a')
    if (!link) return
    e.preventDefault()
    openLink(link)
  }
  const openLink = (link: HTMLAnchorElement) => {
    const href = link.getAttribute('href') ?? ''
    if (href.startsWith('#')) {
      previewRef.current?.querySelector(`#${CSS.escape(safeDecodeURI(href.slice(1), decodeURIComponent))}`)?.scrollIntoView({ behavior: 'smooth' })
    } else if (/^(https?:|mailto:)/i.test(href)) {
      void platform.openExternal(href)
    } else if (tab.path && kindFromPath(href.split('#')[0])) {
      // Links to other documents open as tabs.
      void useWorkspace.getState().openPaths([platform.joinPath(platform.dirname(tab.path), safeDecodeURI(href.split('#')[0]))])
    }
  }

  // How a picture in the preview is edited, or null when it can't be. One written into the text (a
  // data: URI) opens in the Images editor, and saving there rewrites it in place as one change; a
  // picture file opens as itself.
  const imageEdit = (img: HTMLImageElement): (() => void) | null => {
    const raw = img.dataset.writanSrc ?? img.getAttribute('src') ?? ''
    const embedded = /^data:image\/[\w.+-]+;base64,/i.exec(raw)
    const view = viewRef.current
    // Editing a picture written into the text changes the note, which Read mode never does.
    if (embedded) return view && mode !== 'read' ? () => editEmbedded(img, raw, embedded[0].length, view) : null
    if (!raw || !tab.path || tab.path.startsWith('browser:') || /^(https?:|blob:)/i.test(raw)) return null
    const path = picturePath(raw, tab.path)
    return path && IMAGE_EXT.test(path) ? () => void useWorkspace.getState().openPaths([path]) : null
  }

  const onPreviewContextMenu = (e: React.MouseEvent) => {
    const target = e.target as HTMLElement
    const img = target.closest('img')
    const link = target.closest('a')
    const text = window.getSelection()?.toString() ?? ''
    e.preventDefault()
    const bytes = async () => new Uint8Array(await (await fetch(img!.src)).arrayBuffer())
    showFloatingMenu({
      x: e.clientX,
      y: e.clientY,
      items: inGroups([
        [
          { label: 'Copy', shortcut: 'Mod+C', disabled: !text, onSelect: () => document.execCommand('copy') },
          { label: 'Select all', shortcut: 'Mod+A', onSelect: () => articleRef.current && window.getSelection()?.selectAllChildren(articleRef.current) },
        ],
        // One from the web isn't here to copy.
        img && /^(data|blob):/i.test(img.src) ? pictureItems({ bytes, name: '' }, imageEdit(img)) : [],
        link ? [{ label: 'Open link', onSelect: () => openLink(link) }] : [],
      ]),
    })
  }

  const editEmbedded = (img: HTMLImageElement, raw: string, start: number, view: EditorView) => {
    let bytes: Uint8Array
    try {
      bytes = Uint8Array.from(atob(raw.slice(start)), (c) => c.charCodeAt(0))
    } catch {
      return
    }
    // This picture's place in the source: the image syntax from its block's first line on, then
    // the same picture before it in that block.
    const { doc } = view.state
    const block = img.closest<HTMLElement>('[data-line]')
    const line = Number(block?.dataset.line)
    const from = Number.isInteger(line) && line >= 0 && line < doc.lines ? doc.line(line + 1).from : 0
    const same = block ? Array.from(block.querySelectorAll('img')).filter((i) => (i.dataset.writanSrc ?? i.getAttribute('src')) === raw) : [img]
    const found: number[] = []
    ensureSyntaxTree(view.state, doc.length, 1000)?.iterate({
      from,
      enter: (node) => {
        if (node.name !== 'URL' || node.node.parent?.name !== 'Image') return
        // `![…](<data:…>)` puts the address in angle brackets.
        const url = doc.sliceString(node.from, node.to)
        if (url === raw) found.push(node.from)
        else if (url === `<${raw}>`) found.push(node.from + 1)
      },
    })
    const at = found[Math.max(0, same.indexOf(img))]
    if (at === undefined) return
    const spot = { pos: at }
    pictureSpots.current.add(spot)
    void editPicture(tab.id, { key: raw, bytes, name: 'picture', at: spot }, (key, edited, type) => {
      const now = viewRef.current
      if (!now || now.state.doc.sliceString(spot.pos, spot.pos + key.length) !== key) return null
      const next = `data:${type};base64,${toBase64(edited)}`
      const from = spot.pos
      // Its own undo step, never joined to typing just before it.
      now.dispatch({ changes: { from, to: from + key.length, insert: next }, annotations: isolateHistory.of('full') })
      spot.pos = from
      return next
    })
  }

  const goToHeading = (h: Heading) => {
    if (mode !== 'write') {
      const el = previewRef.current?.querySelector<HTMLElement>(`#${CSS.escape(h.slug)}`)
      if (el && previewRef.current) previewRef.current.scrollTo({ top: el.offsetTop - 20, behavior: 'smooth' })
    }
    const view = viewRef.current
    if (view && mode !== 'read') {
      const line = view.state.doc.line(Math.min(h.line + 1, view.state.doc.lines))
      view.dispatch({ selection: { anchor: line.from }, effects: EditorView.scrollIntoView(line.from, { y: 'start', yMargin: 20 }) })
      view.focus()
    }
  }

  useEffect(() => {
    if (findOpen && findQuery.current) runFind(findQuery.current)
    if (!findOpen) findIndex.current = null
  }, [findOpen, runFind])

  useEffect(
    () =>
      registerEditor(tab.id, {
        getBytes: async () => file.getBytes(),
        getRevision: () => file.revision,
        markSaved: () => {
          if (viewRef.current) savedDoc.current = viewRef.current.state.doc
        },
        viewMode: switchMode,
        preview: async () => (await import('../../lib/previews/draw')).markdownPreview(viewRef.current?.state.doc.sliceString(0, 6000) ?? initial),
        find: () => {
          if (mode === 'write' && viewRef.current) openSearchPanel(viewRef.current)
          else setFindOpen(true)
        },
        // CodeMirror's search panel replaces; the preview can't, so show the source beside it.
        replace: () => {
          const view = viewRef.current
          if (!view) return
          if (mode === 'read') switchMode('split')
          setFindOpen(false)
          requestAnimationFrame(() => focusReplace(view))
        },
        print: async () => {
          // Prepare each print in a detached article so overlapping requests never overwrite `#print-root`.
          const liveHtml = renderedRevRef.current === file.revision ? articleRef.current?.innerHTML : undefined
          const html = liveHtml ?? renderMarkdown(viewRef.current?.state.doc.toString() ?? initial).html
          const article = document.createElement('article')
          article.className = 'md-body md-print'
          article.innerHTML = html
          const tempUrls: string[] = []
          const tabPath = tabPathRef.current
          if (tabPath && !tabPath.startsWith('browser:')) {
            const byPath = new Map<string, HTMLImageElement[]>()
            for (const img of article.querySelectorAll('img')) {
              img.loading = 'eager'
              const src = img.getAttribute('src') ?? ''
              if (!src || /^(https?:|data:|blob:)/i.test(src)) continue
              const raw = img.dataset.writanSrc ?? src
              const path = picturePath(raw, tabPath)
              if (!path || !IMAGE_EXT.test(path)) {
                img.classList.add('missing')
                img.removeAttribute('src')
                continue
              }
              const cached = imageUrlsRef.current.get(path)
              if (cached) {
                img.src = cached.url
              } else {
                const list = byPath.get(path) ?? []
                list.push(img)
                byPath.set(path, list)
              }
            }
            await Promise.all(
              [...byPath.entries()].map(async ([path, imgs]) => {
                try {
                  const bytes = await platform.readFile(path)
                  const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: mimeFor(path) }))
                  tempUrls.push(url)
                  for (const img of imgs) img.src = url
                } catch {
                  for (const img of imgs) {
                    img.classList.add('missing')
                    img.removeAttribute('src')
                  }
                }
              }),
            )
          } else {
            for (const img of article.querySelectorAll('img')) img.loading = 'eager'
          }

          const run = async () => {
            const root = document.getElementById('print-root')!
            root.replaceChildren(article)
            // Register the new print generation before awaiting images so an earlier afterprint cannot clear this root.
            schedulePrintCleanup(() => {
              for (const url of tempUrls) URL.revokeObjectURL(url)
            })
            await drawMath([article]).catch(() => false)
            await waitForImages(root)
            window.print()
          }
          const job = printQueue.then(run, run)
          printQueue = job.catch(() => {})
          await job
        },
      }),
    [tab.id, mode, file, initial, switchMode],
  )

  const headings = outlineState.headings

  const outline = (
    <Section title="Outline">
      {headings.length === 0 ? (
        <p className="ed-empty">No headings</p>
      ) : (
        <nav className="list ed-list" aria-label="Outline">
          {headings.map((h, i) => (
            <button
              key={i}
              type="button"
              className={`list-item outline-item ${activeSlug === h.slug ? 'active' : ''}`}
              style={{ paddingLeft: 8 + (h.level - outlineState.minHeadingLevel) * 14 }}
              onClick={() => goToHeading(h)}
            >
              <span className="label">{h.text || 'Untitled'}</span>
            </button>
          ))}
        </nav>
      )}
    </Section>
  )

  const inspector = (
    <InspectorBlocks
      kind="md"
      blocks={{
        export: (
          <Section title="Export">
            <ActGrid columns={1}>
              <Act icon={<Copy size={15} />} label="Save a copy…" onClick={() => void useWorkspace.getState().save(tab.id, { saveAs: true })} />
              <Act icon={<Printer size={15} />} label="Print or save as PDF…" onClick={() => void runPrint(tab.id)} />
            </ActGrid>
          </Section>
        ),
      }}
    />
  )

  return (
    <Workbench tab={tab} left={outline} right={inspector}>
      <div className={`md-split mode-${mode}`}>
        <div className="md-source" ref={sourceHost} inert={mode === 'read'} />
        <div
          className="md-preview"
          ref={previewRef}
          tabIndex={-1}
          onClick={onPreviewClick}
          onContextMenu={onPreviewContextMenu}
          onWheel={stopPendingScroll}
          onPointerDown={stopPendingScroll}
          onKeyDown={(e) => {
            if (SCROLL_KEYS.has(e.key)) stopPendingScroll()
          }}
        >
          <article className="md-body" ref={articleRef} />
        </div>
      </div>
      <FindBar
        open={findOpen}
        onClose={() => setFindOpen(false)}
        onQuery={(q) => runFind(q, 'query')}
        onNext={() => runFind(findQuery.current, 'next')}
        onPrev={() => runFind(findQuery.current, 'prev')}
        count={findState?.count ?? null}
        current={findState?.current ?? null}
      />
      <CanvasBar>
        <ViewSwitch mode={mode} setMode={switchMode} />
      </CanvasBar>
    </Workbench>
  )
}

/**
 * The source line (from 0) at the top of the editor's view. A blank line there shows nothing in
 * the preview, so this skips to the text after it.
 */
function sourceTopLine(view: EditorView) {
  const { doc } = view.state
  let line = doc.lineAt(view.lineBlockAtHeight(view.scrollDOM.scrollTop).from)
  for (let i = 0; i < 20 && !line.text.trim() && line.number < doc.lines; i++) line = doc.line(line.number + 1)
  return line.number - 1
}

/** The addresses of a note's pictures, `![alt](address)` or `![alt][name]` with `[name]: address`. */
function pictureAddresses(state: EditorState): string[] {
  const used: { address?: string; name?: string }[] = []
  const named = new Map<string, string>()
  const text = (node: { from: number; to: number }) => state.sliceDoc(node.from, node.to)
  // As markdown-it compares them: spacing and case don't count.
  const key = (label: string) => label.replace(/^!?\[|\]$/g, '').trim().replace(/\s+/g, ' ').toLowerCase().toUpperCase()
  ensureSyntaxTree(state, state.doc.length, 1000)?.iterate({
    enter: ({ name, node }) => {
      if (name !== 'Image' && name !== 'LinkReference') return
      const url = node.getChild('URL')
      const label = node.getChild('LinkLabel')
      const address = url ? text(url).replace(/^<|>$/g, '') : undefined
      if (name === 'Image') used.push({ address, name: key(label && label.to - label.from > 2 ? text(label) : text(node).replace(/\[\]$/, '')) })
      else if (address && label && !named.has(key(text(label)))) named.set(key(text(label)), address)
    },
  })
  return [...new Set(used.map((u) => u.address ?? named.get(u.name!) ?? ''))].filter((a) => IMAGE_EXT.test(a))
}

async function runPrint(tabId: string) {
  await getEditor(tabId)?.print?.()
}

/** Keys that scroll the preview. Others, like a view shortcut's modifiers, leave it alone. */
const SCROLL_KEYS = new Set(['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' '])

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i

function toBase64(bytes: Uint8Array) {
  let binary = ''
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(binary)
}

/** decodeURI, but a stray % (“50%.png”) stays as it is instead of throwing. */
function safeDecodeURI(s: string, decode = decodeURI) {
  try {
    return decode(s)
  } catch {
    return s
  }
}

function mimeFor(path: string) {
  const ext = path.split('.').pop()?.toLowerCase()
  return ext === 'svg' ? 'image/svg+xml' : ext === 'jpg' ? 'image/jpeg' : `image/${ext}`
}

function waitForImages(root: HTMLElement) {
  return Promise.all(
    Array.from(root.querySelectorAll('img')).map((img) => {
      img.loading = 'eager'
      return img.complete || new Promise((r) => ((img.onload = r), (img.onerror = r)))
    }),
  )
}
