import { markdown, markdownLanguage } from '@codemirror/lang-markdown'
import { HighlightStyle, syntaxHighlighting } from '@codemirror/language'
import { openSearchPanel } from '@codemirror/search'
import { EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { tags } from '@lezer/highlight'
import { Copy, Printer } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { EditorProps } from '../../App'
import { CanvasBar, FindBar, Workbench } from '../../components/Workbench'
import { Section } from '../../components/ui'
import { Act, ActGrid, InspectorBlocks } from '../blocks'
import type { ViewMode } from '../../components/ViewSwitch'
import { initialView, nextView, ViewSwitch } from '../../components/ViewSwitch'
import { baseCodeMirrorExtensions, focusReplace } from '../../lib/codemirror'
import { kindFromPath } from '../../lib/kinds'
import { TextFile } from '../../lib/textcodec'
import * as platform from '../../lib/platform'
import { getEditor, registerEditor, useWorkspace } from '../../state/workspace'
import { documentReady } from '../../lib/analytics/documents'
import { schedulePrintCleanup } from '../../lib/print'
import { codeLanguages } from './languages'
import type { Heading } from './render'
import { renderMarkdown } from './render'
import './markdown.css'

const NEW_NOTE = '# Untitled\n\n'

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
  { tag: [tags.keyword, tags.operator], color: '#c678dd' },
  { tag: [tags.string, tags.special(tags.string)], color: '#98c379' },
  { tag: [tags.number, tags.bool, tags.atom], color: '#d19a66' },
  { tag: tags.comment, color: 'var(--fg-faint)', fontStyle: 'italic' },
  { tag: [tags.function(tags.variableName), tags.propertyName], color: '#61afef' },
])

export default function MarkdownEditor({ tab, active }: EditorProps) {
  const file = useMemo(() => new TextFile(tab.bytes, NEW_NOTE), [tab.bytes])
  const initial = file.text
  const [previewRev, setPreviewRev] = useState(0)
  const [mode, setMode] = useState<ViewMode>(initialView(!!tab.bytes))
  const [rendered, setRendered] = useState(() => renderMarkdown(initial))
  const [activeSlug, setActiveSlug] = useState<string | null>(null)
  const [findOpen, setFindOpen] = useState(false)
  const [findState, setFindState] = useState<{ count: number; current: number } | null>(null)
  const savedText = useRef(initial)
  const viewRef = useRef<EditorView | null>(null)
  const sourceHost = useRef<HTMLDivElement>(null)
  const previewRef = useRef<HTMLDivElement>(null)
  const findQuery = useRef('')
  const leftOpen = useWorkspace((s) => (s.split?.includes(tab.id) ? !!s.splitPanels[tab.id]?.left : s.leftOpen.md))
  const markDirty = useWorkspace((s) => s.markDirty)
  const needsPreview = mode !== 'write' || leftOpen

  // Re-render the preview shortly after typing stops; skip work while hidden in write mode.
  useEffect(() => {
    if (!needsPreview) return
    if (previewRev === 0) return
    const src = viewRef.current?.state.doc.toString() ?? initial
    const delay = mode === 'write' ? 600 : src.length > 200_000 ? 300 : 60
    const t = setTimeout(() => setRendered(renderMarkdown(src)), delay)
    return () => clearTimeout(t)
  }, [previewRev, mode, needsPreview, initial])

  const onDocChange = useCallback(
    (doc: EditorView['state']['doc']) => {
      setPreviewRev((r) => r + 1)
      const lenDiffers = doc.length !== savedText.current.length
      markDirty(tab.id, lenDiffers || doc.toString() !== savedText.current)
    },
    [markDirty, tab.id],
  )

  // CodeMirror lives as long as the tab; it's hidden rather than destroyed in preview mode.
  useEffect(() => {
    if (!sourceHost.current) return
    const view = new EditorView({
      parent: sourceHost.current,
      state: EditorState.create({
        doc: initial,
        extensions: [
          ...baseCodeMirrorExtensions('Start writing…'),
          markdown({ base: markdownLanguage, codeLanguages }),
          syntaxHighlighting(highlight),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) {
              file.update(u.changes)
              onDocChange(u.state.doc)
            }
          }),
          EditorView.domEventHandlers({
            scroll: () => syncPreviewToSource(),
          }),
        ],
      }),
    })
    viewRef.current = view
    documentReady(tab.id)
    return () => view.destroy()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    if (active && mode !== 'read') viewRef.current?.focus()
  }, [active, mode])

  /** Keep the preview roughly aligned with the editor in split view (RAF-throttled). */
  const syncFrame = useRef(0)
  const syncPreviewToSource = () => {
    if (syncFrame.current) return
    syncFrame.current = requestAnimationFrame(() => {
      syncFrame.current = 0
      const view = viewRef.current
      const preview = previewRef.current
      if (!view || !preview || preview.offsetParent === null) return
      const top = view.lineBlockAtHeight(view.scrollDOM.scrollTop)
      const line = view.state.doc.lineAt(top.from).number - 1
      const blocks = preview.querySelectorAll<HTMLElement>('[data-line]')
      let target: HTMLElement | undefined
      for (const block of blocks) {
        if (Number(block.dataset.line) <= line) target = block
        else break
      }
      preview.scrollTop = target ? target.offsetTop - 24 : 0
    })
  }
  useEffect(() => () => cancelAnimationFrame(syncFrame.current), [])

  // Track which heading is on screen to highlight it in the outline.
  useEffect(() => {
    const preview = previewRef.current
    if (!preview || mode === 'write') return
    let frame = 0
    const update = () => {
      frame = 0
      let current: string | null = null
      for (const h of preview.querySelectorAll<HTMLElement>('h1[id],h2[id],h3[id],h4[id],h5[id],h6[id]')) {
        if (h.offsetTop - preview.scrollTop < 80) current = h.id
        else break
      }
      setActiveSlug(current)
    }
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(update)
    }
    update()
    preview.addEventListener('scroll', onScroll, { passive: true })
    return () => {
      preview.removeEventListener('scroll', onScroll)
      cancelAnimationFrame(frame)
    }
  }, [mode, rendered])

  // Relative images resolve against the file's folder. Keep existing Blob URLs across preview
  // re-renders while revalidating file bytes so replaced images update without flickering unchanged ones.
  const imageUrls = useRef(new Map<string, { url: string; len: number; hash: number }>())
  useEffect(() => {
    const cache = imageUrls.current
    return () => {
      for (const entry of cache.values()) URL.revokeObjectURL(entry.url)
      cache.clear()
    }
  }, [tab.path])

  useEffect(() => {
    const preview = previewRef.current
    if (!preview || !tab.path || tab.path.startsWith('browser:')) return
    const dir = platform.dirname(tab.path)
    const cache = imageUrls.current
    const used = new Set<string>()
    let live = true
    const byPath = new Map<string, HTMLImageElement[]>()
    for (const img of preview.querySelectorAll('img')) {
      const raw = img.dataset.writanSrc ?? img.getAttribute('src') ?? ''
      if (!raw || /^(https?:|data:|blob:)/i.test(raw)) continue
      img.dataset.writanSrc = raw
      const path = raw.startsWith('/') ? raw : platform.joinPath(dir, safeDecodeURI(raw))
      // Only pictures: a document mustn't make the app read /dev/zero or a huge file.
      if (!IMAGE_EXT.test(path)) {
        img.classList.add('missing')
        continue
      }
      used.add(path)
      const cached = cache.get(path)
      if (cached) img.src = cached.url
      let list = byPath.get(path)
      if (!list) {
        list = []
        byPath.set(path, list)
      }
      list.push(img)
    }
    for (const [path, imgs] of byPath) {
      void platform
        .readFile(path)
        .then((bytes) => {
          if (!live) return
          let h = 2166136261
          for (let i = 0; i < bytes.length; i++) h = Math.imul(h ^ bytes[i], 16777619)
          const existing = cache.get(path)
          let url = existing?.url
          if (!existing || existing.len !== bytes.length || existing.hash !== h) {
            if (existing) URL.revokeObjectURL(existing.url)
            url = URL.createObjectURL(new Blob([bytes as BlobPart], { type: mimeFor(path) }))
            cache.set(path, { url, len: bytes.length, hash: h })
          }
          for (const img of imgs) {
            img.classList.remove('missing')
            if (img.src !== url) img.src = url!
          }
        })
        .catch(() => {
          if (!live) return
          const existing = cache.get(path)
          if (existing) {
            URL.revokeObjectURL(existing.url)
            cache.delete(path)
          }
          for (const img of imgs) img.classList.add('missing')
        })
    }
    for (const [path, entry] of cache) {
      if (!used.has(path)) {
        URL.revokeObjectURL(entry.url)
        cache.delete(path)
      }
    }
    return () => {
      live = false
    }
  }, [rendered, tab.path])

  const onPreviewClick = (e: React.MouseEvent) => {
    const target = e.target as HTMLElement
    const link = target.closest('a')
    if (!link) return
    const href = link.getAttribute('href') ?? ''
    e.preventDefault()
    if (href.startsWith('#')) {
      previewRef.current?.querySelector(`#${CSS.escape(safeDecodeURI(href.slice(1), decodeURIComponent))}`)?.scrollIntoView({ behavior: 'smooth' })
    } else if (/^(https?:|mailto:)/i.test(href)) {
      void platform.openExternal(href)
    } else if (tab.path && kindFromPath(href.split('#')[0])) {
      // Links to other documents open as tabs.
      void useWorkspace.getState().openPaths([platform.joinPath(platform.dirname(tab.path), safeDecodeURI(href.split('#')[0]))])
    }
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

  // ── Find in preview (the source editor uses CodeMirror's own search panel).
  const runFind = (query: string, backwards = false) => {
    findQuery.current = query
    const preview = previewRef.current
    if (!preview || !query) {
      setFindState(null)
      return
    }
    const haystack = preview.innerText.toLowerCase()
    const needle = query.toLowerCase()
    let count = 0
    for (let i = haystack.indexOf(needle); i !== -1; i = haystack.indexOf(needle, i + needle.length)) count++
    // window.find is non-standard but supported by WebKit; it selects and scrolls to the match.
    const find = (window as unknown as { find?: (...args: unknown[]) => boolean }).find
    if (count && find) {
      if (!preview.contains(window.getSelection()?.anchorNode ?? null)) {
        const range = document.createRange()
        range.setStart(preview, 0)
        range.collapse(true)
        window.getSelection()?.removeAllRanges()
        window.getSelection()?.addRange(range)
      }
      find(query, false, backwards, true, false, false, false)
    }
    setFindState({ count, current: currentMatchIndex(preview, needle) })
  }

  useEffect(
    () =>
      registerEditor(tab.id, {
        getBytes: async () => file.getBytes(),
        getRevision: () => file.revision,
        markSaved: () => {
          savedText.current = viewRef.current?.state.doc.toString() ?? initial
        },
        viewMode: (next) => setMode((m) => nextView(m, next)),
        preview: async () => (await import('../../lib/previews/draw')).markdownPreview(viewRef.current?.state.doc.sliceString(0, 6000) ?? initial),
        find: () => {
          if (mode === 'write' && viewRef.current) openSearchPanel(viewRef.current)
          else setFindOpen(true)
        },
        // CodeMirror's search panel replaces; the preview can't, so show the source beside it.
        replace: () => {
          const view = viewRef.current
          if (!view) return
          if (mode === 'read') setMode('split')
          setFindOpen(false)
          requestAnimationFrame(() => focusReplace(view))
        },
        print: async () => {
          const root = document.getElementById('print-root')!
          // Reuse the live preview so images already resolved from disk come along.
          const html = previewRef.current?.querySelector('article')?.innerHTML ?? renderMarkdown(viewRef.current?.state.doc.toString() ?? initial).html
          root.innerHTML = `<article class="md-body md-print">${html}</article>`
          await waitForImages(root)
          schedulePrintCleanup()
          window.print()
        },
      }),
    [tab.id, mode, file],
  )

  const headings = rendered.headings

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
              style={{ paddingLeft: 8 + (h.level - rendered.minHeadingLevel) * 14 }}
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
        <div className="md-source" ref={sourceHost} />
        <div className="md-preview" ref={previewRef} onClick={onPreviewClick}>
          <article className="md-body" dangerouslySetInnerHTML={{ __html: rendered.html }} />
        </div>
      </div>
      <FindBar
        open={findOpen}
        onClose={() => setFindOpen(false)}
        onQuery={(q) => runFind(q)}
        onNext={() => runFind(findQuery.current)}
        onPrev={() => runFind(findQuery.current, true)}
        count={findState?.count ?? null}
        current={findState?.current ?? null}
      />
      <CanvasBar>
        <ViewSwitch mode={mode} setMode={setMode} />
      </CanvasBar>
    </Workbench>
  )
}

async function runPrint(tabId: string) {
  await getEditor(tabId)?.print?.()
}

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|avif|bmp|ico|svg)$/i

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

function currentMatchIndex(root: HTMLElement, needle: string) {
  const sel = window.getSelection()
  if (!sel || !sel.rangeCount || !root.contains(sel.anchorNode)) return 0
  const range = document.createRange()
  range.setStart(root, 0)
  range.setEnd(sel.getRangeAt(0).startContainer, sel.getRangeAt(0).startOffset)
  const before = range.toString().toLowerCase()
  let n = 0
  for (let i = before.indexOf(needle); i !== -1; i = before.indexOf(needle, i + needle.length)) n++
  return n
}

function waitForImages(root: HTMLElement) {
  return Promise.all(
    Array.from(root.querySelectorAll('img')).map(
      (img) => img.complete || new Promise((r) => ((img.onload = r), (img.onerror = r))),
    ),
  )
}
