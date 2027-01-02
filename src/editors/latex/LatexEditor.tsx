import { useEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import type { EditorProps } from '../../App'
import { CenterState } from '../../components/ui'
import { nextView, useView, ViewSwitch } from '../../components/ViewSwitch'
import { CanvasBar, Workbench } from '../../components/Workbench'
import { isTauri, readFile, saveBytesAs, showError } from '../../lib/platform'
import { isServerPath } from '../../lib/remote'
import { useSettings } from '../../state/settings'
import { forgetTexBuild, texService } from '../../lib/tex'
import { projectService } from './texProject'
import { texTestHook, useTex } from '../../state/tex'
import { previewHooks, registerEditor, useWorkspace } from '../../state/workspace'
import { documentFailed, documentReady } from '../../lib/analytics/documents'
import { spellingAvailable, spellingService } from '../../lib/spelling'
import type { LatexInstance, TexService } from './types'
import { mountEditor } from './editor'
import { inputPath, openInput, setTexBuild, showInPdf, showSource, useTexJump, type PdfPoint } from './synctex'
import type { HostPdfView } from './PdfPreview'

const VIEWS = { read: 'PDF', split: 'Source and PDF', write: 'Source' }

/** Puts the editor's sidebar element into Writan's sidebar while that is open. */
function SidebarSlot({ element }: { element: HTMLElement }) {
  const slot = useRef<HTMLDivElement>(null)
  useEffect(() => {
    slot.current!.appendChild(element)
    return () => element.remove()
  }, [element])
  return <div ref={slot} />
}

/** context.createPdfView: the PDF engine and viewer load the first time a document asks for one. */
function lazyPdfView(element: HTMLElement, onPoint?: (point: PdfPoint) => void): HostPdfView {
  const view = import('./PdfPreview').then((m) => m.createPdfView(element, onPoint))
  return {
    show: async (bytes) => (await view).show(bytes),
    zoom: (direction) => void view.then((v) => v.zoom(direction)),
    reveal: (point) => void view.then((v) => v.reveal(point)),
    firstPage: async () => (await view).firstPage(),
    destroy: () => void view.then((v) => v.destroy()),
  }
}

/**
 * Home's preview of a LaTeX file: page 1 of the PDF on show, once that PDF was compiled
 * from the saved source. Writan sees each compile (context.tex) and each PDF shown
 * (context.createPdfView), so it needs no compile of its own. A file never compiled has none.
 * The PDF's digest is part of the preview's stamp: a recompile of the same source can change it.
 */
function compiledPreview(tabId: string, tex: TexService) {
  /** The source each compiled PDF came from. */
  const sources = new WeakMap<Uint8Array, { source: string; job: string; dir: string | null; root?: string }>()
  let compiledIn: string | null = null
  let view: HostPdfView | null = null
  /** The source of the PDF on show and its digest; null while one is loading, or when it isn't a compile's. */
  let shown: { source: string; key: string } | null = null
  let shows = 0
  return {
    tex: {
      ...tex,
      showInPdf: (line, options) => showInPdf(tabId, line, options?.here),
      openInput: async (file, line) => {
        return !!compiledIn && openInput(tabId, compiledIn, file, line)
      },
      readInput: async (file) => {
        return compiledIn && new TextDecoder().decode(await readFile(inputPath(compiledIn, file)))
      },
      compile: async (source, options) => {
        setTexBuild(tabId, null)
        const path = currentPath(tabId)
        // TeX reads files, and a server's file is never copied to this computer (docs/internals/servers.md).
        if (isServerPath(path)) throw new Error('TeX runs on this computer, and files on a server stay there. To make the PDF, save a copy on this computer.')
        const root = options.project?.path
        const job = options.project?.title ?? useWorkspace.getState().tabs.find((t) => t.id === tabId)?.title
        const dir = root ? folderOf(root) : path && folderOf(path)
        compiledIn = dir
        const result = await tex.compile(source, options)
        if (result.pdf && job) sources.set(result.pdf, { source, job, dir, root })
        return result
      },
    } satisfies TexService,
    createPdfView(element: HTMLElement): HostPdfView {
      const v = lazyPdfView(element, (point) => void showSource(tabId, point))
      view = v
      return {
        ...v,
        destroy() {
          view = null
          setTexBuild(tabId, null)
          v.destroy()
        },
        show: async (bytes) => {
          const n = ++shows
          shown = null
          await v.show(bytes)
          const build = sources.get(bytes)
          if (n !== shows || view !== v || !build) return
          setTexBuild(tabId, build)
          const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes as Uint8Array<ArrayBuffer>))
          if (n !== shows) return
          shown = { source: build.source, key: Array.from(hash.subarray(0, 16), (b) => b.toString(16).padStart(2, '0')).join('') }
          previewHooks.redraw(tabId)
        },
      }
    },
    reveal: (point: PdfPoint) => view?.reveal(point),
    async preview(saved: () => Promise<Uint8Array>): Promise<HTMLCanvasElement | null> {
      const n = shows
      const now = shown
      if (now === null || !view) return null
      // Not compiled since the last save yet: the next compile asks again.
      if (new TextDecoder().decode(await saved()) !== now.source) return null
      const canvas = await view.firstPage()
      return n === shows ? canvas : null
    },
    key: () => shown?.key ?? null,
  }
}

/** The tab's file now (Save As can move it), unless it only lives in the browser's memory. */
function currentPath(tabId: string): string | null {
  const path = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.path ?? null
  return path && !path.startsWith('browser:') ? path : null
}

const folderOf = (path: string) => path.slice(0, Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')))

/** A LaTeX document: editor.ts fills a plain element, and this connects it to its tab. */
export default function LatexEditor({ tab, active }: EditorProps) {
  const host = useRef<HTMLDivElement>(null)
  const instance = useRef<LatexInstance | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [ready, setReady] = useState(false)
  const [view, setView] = useView(tab)
  // Outlives the sidebar being hidden.
  const [sidebar] = useState(() => document.createElement('div'))
  const preview = useRef<ReturnType<typeof compiledPreview> | null>(null)

  useEffect(() => {
    let opened: string | null = null
    const service = isTauri || texTestHook()
      ? texService(
          tab.id,
          () => {
            const path = currentPath(tab.id)
            return path && folderOf(path)
          },
          () => useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.title ?? tab.title,
        )
      : undefined
    preview.current = service ? compiledPreview(tab.id, { ...service, ...projectService(tab.id) }) : null
    const tex = preview.current?.tex
    try {
      instance.current = mountEditor(host.current!, {
        bytes: tab.bytes,
        title: tab.title,
        onChange: () => useWorkspace.getState().markDirty(tab.id, true),
        sidebar,
        previewDelay: () => useSettings.getState().previewDelay,
        openDocument: ({ bytes, name }) => {
          opened = useWorkspace.getState().openUnsaved(bytes, name, { replace: opened, near: currentPath(tab.id), from: tab.id })
        },
        updateDocument: ({ bytes }) => !!opened && useWorkspace.getState().refreshUnsaved(opened, bytes),
        saveFile: ({ bytes, name }) =>
          saveBytesAs(name, bytes, currentPath(tab.id), undefined, tab.id).catch(async (err) => {
            await showError(err instanceof Error ? err.message : String(err), 'Couldn’t save the PDF')
            return false
          }),
        createPdfView: preview.current ? preview.current.createPdfView : lazyPdfView,
        tex,
        spelling: spellingAvailable() ? spellingService : undefined,
      })
      instance.current.setView(view)
      setReady(true)
      documentReady(tab.id)
    } catch (err) {
      documentFailed(tab.id, 'parse')
      setError(err instanceof Error ? err.message : String(err))
    }
    return () => {
      instance.current?.destroy()
      instance.current = null
      if (tex) forgetTexBuild(tab.id)
    }
    // The tab remounts with a new loadId (see EditorSlot) when its bytes change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    if (ready) instance.current?.setActive(active)
  }, [active, ready])

  useEffect(() => {
    if (ready) instance.current?.setView(view)
  }, [view, ready])

  useEffect(() => useTex.subscribe((s, last) => {
    if (s.status?.installed && !last.status?.installed) instance.current?.texInstalled()
  }), [])

  const jump = useTexJump((s) => s.jump?.id === tab.id ? s.jump : null)
  useEffect(() => {
    if (!jump || !ready || !active) return
    if ('line' in jump) {
      if (view === 'read') return setView('split')
      instance.current?.goToLine(jump.line)
    } else {
      if (view === 'write') return setView('split')
      preview.current?.reveal(jump.point)
    }
    useTexJump.setState({ jump: null })
  }, [jump, ready, active, view])

  useEffect(() => {
    if (!ready) return
    const it = instance.current!
    // The search panel is in the source. Shown first, as switching the view takes the focus.
    const inSource = (run: () => void) => {
      flushSync(() => setView((v) => (v === 'read' ? 'split' : v)))
      run()
    }
    const unregister = registerEditor(tab.id, {
      getBytes: () => it.getBytes(),
      markSaved: () => it.markSaved(),
      find: () => inSource(() => it.find()),
      replace: () => inSource(() => it.replace()),
      zoom: (direction) => it.zoom(direction),
      viewMode: (command) => setView((v) => nextView(v, command)),
      preview: preview.current ? () => preview.current!.preview(() => it.getBytes()) : undefined,
      previewKey: preview.current ? () => preview.current!.key() : undefined,
    })
    useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
    return unregister
  }, [tab.id, tab.loadId, ready])

  if (error) {
    return (
      <CenterState title={`Couldn’t open “${tab.title}”`}>
        <p className="muted">{error}</p>
      </CenterState>
    )
  }
  return (
    <Workbench tab={tab} left={<SidebarSlot element={sidebar} />}>
      <div className="latex-editor">
        {/* editor.ts owns this element and everything in it. */}
        <div className="latex-editor-host" ref={host} />
        {ready && (
          <CanvasBar>
            <ViewSwitch mode={view} setMode={setView} labels={VIEWS} />
          </CanvasBar>
        )}
      </div>
    </Workbench>
  )
}
