import { useEffect, useRef, useState } from 'react'
import type { EditorProps } from '../App'
import { Button, CenterState } from '../components/ui'
import type { ViewMode } from '../components/ViewSwitch'
import { initialView, nextView, ViewSwitch } from '../components/ViewSwitch'
import { CanvasBar, FindBar, Workbench } from '../components/Workbench'
import { KINDS } from '../lib/kinds'
import { getPackMeta } from '../lib/ocr/catalog'
import { useOcrPacks } from '../lib/ocr/packs'
import { isTauri, openExternal, saveBytesAs, shortcut, showError } from '../lib/platform'
import { schedulePrintCleanup } from '../lib/print'
import { installSettled, pluginBaseUrl } from '../state/plugins'
import { useSettings } from '../state/settings'
import { forgetTexBuild, texService } from '../lib/tex'
import { texTestHook } from '../state/tex'
import { previewHooks, registerEditor, useWorkspace } from '../state/workspace'
import { documentFailed, documentReady } from '../lib/analytics/documents'
import { spellingAvailable, spellingService } from '../lib/spelling'
import type { ImageOcrService, PluginEditor as Instance, PluginModule, SearchResult, TexService } from './api'
import type { HostPdfView } from './PdfPreview'
import { PLUGIN_API_VERSION } from './api'
import { pluginForKind } from './catalog'

const modules = new Map<string, Promise<PluginModule>>()

function imageOcrService(title: () => string): ImageOcrService {
  return {
    selectedLanguages: () => useOcrPacks.getState().selectedLangs.map((code) => getPackMeta(code)?.name ?? code),
    async recognize({ bytes, mime }, { signal, onProgress }) {
      const [{ recognizeImage, saveOcrCopy }, { ocrResultsToPlainText, ocrResultsToMarkdown, ocrResultsToDocx }, { pageText, searchPageText }] = await Promise.all([
        import('../lib/convert'),
        import('../lib/ocr/toDocx'),
        import('../editors/pdf/ocr'),
      ])
      const result = await recognizeImage(bytes, mime, signal, onProgress)
      signal?.throwIfAborted()
      const pages = [result.page]
      const { widthPx: width, heightPx: height } = result.page
      // Found the way a scanned PDF page is: the same folding of case, quotes and dashes.
      const words = pageText(result.page, { width, height })
      return {
        text: ocrResultsToPlainText(pages),
        markdown: ocrResultsToMarkdown(pages),
        width,
        height,
        find: (query) => searchPageText(words, query).map((m) => m.boxes),
        saveDocx: async () => {
          const name = title()
          return saveOcrCopy(`${name} (OCR).docx`, await ocrResultsToDocx(pages, name))
        },
        saveSearchablePdf: async (buildSignal) => {
          const pdf = await result.buildSearchablePdf(buildSignal)
          buildSignal?.throwIfAborted()
          return saveOcrCopy(`${title()} (OCR).pdf`, pdf, buildSignal)
        },
      }
    },
  }
}

/** A plugin's module, loaded once per launch. */
function loadModule(kind: string): Promise<PluginModule> {
  const plugin = pluginForKind(kind)
  let module = modules.get(plugin.id)
  if (!module) {
    // An update downloading at launch replaces the files; load the new ones once it's done.
    module = installSettled(plugin.id)
      .then(() => import.meta.env.VITE_MOBILE === '1' && plugin.id === 'images'
        ? import('../../plugins/images/index')
        : import(/* @vite-ignore */ `${pluginBaseUrl(plugin)}index.js`))
      .then((m: PluginModule) => {
      if (m.apiVersion !== PLUGIN_API_VERSION) throw new Error(`This version of the ${plugin.name} plugin doesn't fit this version of Writan.`)
      return m
    })
    // A failed load (not downloaded yet, offline) can be tried again.
    module.catch(() => modules.delete(plugin.id))
    modules.set(plugin.id, module)
  }
  return module
}

/** Puts the plugin's sidebar element into Writan's sidebar while that is open. */
function SidebarSlot({ element }: { element: HTMLElement }) {
  const slot = useRef<HTMLDivElement>(null)
  useEffect(() => {
    slot.current!.appendChild(element)
    return () => element.remove()
  }, [element])
  return <div ref={slot} />
}

/** context.createPdfView: the PDF engine and viewer load the first time a plugin asks for one. */
function lazyPdfView(element: HTMLElement): HostPdfView {
  const view = import('./PdfPreview').then((m) => m.createPdfView(element))
  return {
    show: async (bytes) => (await view).show(bytes),
    zoom: (direction) => void view.then((v) => v.zoom(direction)),
    firstPage: async () => (await view).firstPage(),
    destroy: () => void view.then((v) => v.destroy()),
  }
}

/**
 * Home's preview of a LaTeX file: page 1 of the PDF the plugin shows, once that PDF was compiled
 * from the saved source. Writan sees each compile (context.tex) and each PDF shown
 * (context.createPdfView), so it needs no compile of its own. A file never compiled has none.
 * The PDF's digest is part of the preview's stamp: a recompile of the same source can change it.
 */
function compiledPreview(tabId: string, tex: TexService) {
  /** The source each compiled PDF came from. */
  const sources = new WeakMap<Uint8Array, string>()
  let view: HostPdfView | null = null
  /** The source of the PDF on show and its digest; null while one is loading, or when it isn't a compile's. */
  let shown: { source: string; key: string } | null = null
  let shows = 0
  return {
    tex: {
      ...tex,
      compile: async (source, options) => {
        const result = await tex.compile(source, options)
        if (result.pdf) sources.set(result.pdf, source)
        return result
      },
    } satisfies TexService,
    createPdfView(element: HTMLElement): HostPdfView {
      const v = lazyPdfView(element)
      view = v
      return {
        ...v,
        show: async (bytes) => {
          const n = ++shows
          shown = null
          await v.show(bytes)
          const source = sources.get(bytes)
          if (n !== shows || view !== v || source === undefined) return
          const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes as Uint8Array<ArrayBuffer>))
          if (n !== shows) return
          shown = { source, key: Array.from(hash.subarray(0, 16), (b) => b.toString(16).padStart(2, '0')).join('') }
          previewHooks.redraw(tabId)
        },
      }
    },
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

/** Hosts a plugin bundle's editor (Images, and any optional plugin): it renders into a plain element and talks through plugins/api.ts. */
export default function PluginEditor({ tab, active }: EditorProps) {
  const host = useRef<HTMLDivElement>(null)
  const instance = useRef<Instance | null>(null)
  /** `start`: the plugin didn't load. `open`: it did, but couldn't open this file. */
  const [error, setError] = useState<{ stage: 'start' | 'open'; message: string } | null>(null)
  const [ready, setReady] = useState(false)
  const [view, setView] = useState<ViewMode>(() => initialView(!!tab.bytes))
  const [findOpen, setFindOpen] = useState(false)
  const findOpenNow = useRef(false)
  findOpenNow.current = findOpen
  const [findFocus, setFindFocus] = useState(0)
  const [found, setFound] = useState<SearchResult | null>(null)
  const findQuery = useRef('')
  const theme = useWorkspace((s) => s.theme)
  const plugin = pluginForKind(tab.kind)
  // Kinds with a sidebar get an element in it that outlives the sidebar being hidden.
  const [sidebar] = useState(() => (KINDS[tab.kind].panels.left ? document.createElement('div') : null))
  const preview = useRef<ReturnType<typeof compiledPreview> | null>(null)

  useEffect(() => {
    let cancelled = false
    let mounted: Instance | null = null
    let opened: string | null = null
    const service = plugin.services?.includes('tex') && (isTauri || texTestHook())
      ? texService(
          tab.id,
          () => {
            const path = currentPath(tab.id)
            return path && folderOf(path)
          },
          () => useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.title ?? tab.title,
        )
      : undefined
    preview.current = service ? compiledPreview(tab.id, service) : null
    const tex = preview.current?.tex
    void (async () => {
      let stage: 'start' | 'open' = 'start'
      try {
        const module = await loadModule(tab.kind)
        if (cancelled || !host.current) return
        stage = 'open'
        mounted = await module.mount(host.current, {
          bytes: tab.bytes,
          title: tab.title,
          theme: useWorkspace.getState().theme,
          onChange: () => useWorkspace.getState().markDirty(tab.id, true),
          openExternal: (url) => void openExternal(url),
          sidebar: sidebar ?? undefined,
          searchChanged: (result) => setFound(result),
          path: currentPath(tab.id),
          previewDelay: () => useSettings.getState().previewDelay,
          openDocument: ({ bytes, name }) => {
            opened = useWorkspace.getState().openUnsaved(bytes, name, opened)
          },
          updateDocument: ({ bytes }) => !!opened && useWorkspace.getState().refreshUnsaved(opened, bytes),
          saveFile: ({ bytes, name }) =>
            saveBytesAs(name, bytes).catch(async (err) => {
              await showError(err instanceof Error ? err.message : String(err))
              return false
            }),
          createPdfView: preview.current ? preview.current.createPdfView : lazyPdfView,
          shortcut,
          imageOcr: plugin.id === 'images'
            ? imageOcrService(() => useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.title ?? tab.title)
            : undefined,
          tex,
          spelling: spellingAvailable() ? spellingService : undefined,
          print: async (content) => {
            const root = document.getElementById('print-root')!
            const page = document.createElement('div')
            page.className = 'print-page'
            page.appendChild(content)
            root.replaceChildren(page)
            schedulePrintCleanup()
            window.print()
          },
        })
        if (cancelled) return mounted.destroy()
        instance.current = mounted
        mounted.setView?.(view)
        setReady(true)
        documentReady(tab.id)
      } catch (err) {
        if (cancelled) return
        documentFailed(tab.id, stage === 'start' ? 'plugin' : 'parse')
        setError({ stage, message: err instanceof Error ? err.message : String(err) })
      }
    })()
    return () => {
      cancelled = true
      mounted?.destroy()
      instance.current = null
      if (tex) forgetTexBuild(tab.id)
    }
    // The tab remounts with a new loadId (see EditorSlot) when its bytes change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    if (ready) instance.current?.setTheme?.(theme)
  }, [theme, ready])

  useEffect(() => {
    if (ready) instance.current?.setActive?.(active)
  }, [active, ready])

  useEffect(() => {
    if (ready) instance.current?.setView?.(view)
  }, [view, ready])

  useEffect(() => {
    if (!ready) return
    const it = instance.current!
    const unregister = registerEditor(tab.id, {
      getBytes: () => it.getBytes(),
      markSaved: it.markSaved && (() => it.markSaved!()),
      find: it.search
        ? () => {
            setFindFocus((n) => n + 1)
            if (findOpenNow.current) return
            setFindOpen(true)
            // The bar comes back with its last query: show its matches again (and let a picture start reading).
            setFound(it.search!(findQuery.current, 0))
          }
        : it.find && (() => it.find!()),
      zoom: it.zoom && ((direction) => it.zoom!(direction)),
      print: it.print && (() => it.print!()),
      actions: it.recognizeText ? { 'ocr-document': () => it.recognizeText!() } : undefined,
      viewMode: it.setView && ((command) => setView((v) => nextView(v, command))),
      preview: preview.current ? () => preview.current!.preview(() => it.getBytes()) : undefined,
      previewKey: preview.current ? () => preview.current!.key() : undefined,
    })
    useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
    return unregister
  }, [tab.id, tab.loadId, ready])

  const search = (step: 1 | -1 | 0) => {
    const it = instance.current
    if (it?.search) setFound(it.search(findQuery.current, step))
  }

  if (error?.stage === 'open') {
    return (
      <CenterState title={`Couldn’t open “${tab.title}”`}>
        <p className="muted">{error.message}</p>
      </CenterState>
    )
  }
  if (error) {
    return (
      <CenterState title={`Couldn’t start ${plugin.name}`}>
        <p className="muted">{error.message}</p>
        <Button onClick={() => useSettings.getState().setOpen(true, 'plugins')}>Open Settings</Button>
      </CenterState>
    )
  }
  const editor = (
    <div className="plugin-editor">
      {/* The plugin owns this element and everything in it. */}
      <div className="plugin-editor-host" ref={host} />
      {!ready && (
        <div className="plugin-editor-loading">
          <CenterState spinner />
        </div>
      )}
      <FindBar
        open={findOpen}
        onClose={() => {
          setFindOpen(false)
          // The bar keeps the query for next time; the highlights go.
          instance.current?.search?.('', 0)
          setFound(null)
        }}
        onQuery={(query) => {
          findQuery.current = query
          search(0)
        }}
        onNext={() => search(1)}
        onPrev={() => search(-1)}
        focusRequest={findFocus}
        count={found && !found.pending ? found.count : null}
        current={found && !found.pending ? Math.max(0, found.current) : null}
      />
      {ready && instance.current?.views && (
        <CanvasBar>
          <ViewSwitch mode={view} setMode={setView} labels={instance.current.views} />
        </CanvasBar>
      )}
    </div>
  )
  if (!sidebar) return editor
  return (
    <Workbench tab={tab} left={<SidebarSlot element={sidebar} />}>
      {editor}
    </Workbench>
  )
}
