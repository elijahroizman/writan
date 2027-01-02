import { useEffect, useRef, useState } from 'react'
import type { EditorProps } from '../../App'
import { ConvertedNote } from '../../components/ConvertedNote'
import { FindBar } from '../../components/Workbench'
import { documentReady } from '../../lib/analytics/documents'
import { registerActiveEditorFocus } from '../../lib/editorFocus'
import { previewHooks, registerEditor, saveNear, useWorkspace } from '../../state/workspace'
import { mountViewer, type ImageSearchResult, type ImageViewer } from './viewer'
import './image.css'

/** Built-in viewer and touch-up editor for pictures. */
export default function ImageEditor({ tab, active }: EditorProps) {
  const host = useRef<HTMLDivElement>(null)
  const instance = useRef<ImageViewer | null>(null)
  const [findOpen, setFindOpen] = useState(false)
  const findOpenNow = useRef(false)
  findOpenNow.current = findOpen
  const [findFocus, setFindFocus] = useState(0)
  const [found, setFound] = useState<ImageSearchResult | null>(null)
  const findQuery = useRef('')

  useEffect(() => {
    if (!host.current) return
    let opened: string | null = null
    const path = tab.path && !tab.path.startsWith('browser:') ? tab.path : null
    const near = () => saveNear(useWorkspace.getState().tabs.find((t) => t.id === tab.id) ?? tab)
    const viewer = mountViewer(host.current, {
      bytes: tab.bytes,
      title: () => useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.title ?? tab.title,
      path,
      near,
      active,
      onChange: () => useWorkspace.getState().markDirty(tab.id, true),
      onOpenCopy: ({ bytes, name }) => {
        opened = useWorkspace.getState().openUnsaved(bytes, name, { replace: opened, near: near(), from: tab.id })
      },
      onSearchChanged: (result) => setFound(result),
      onShown: () => previewHooks.redraw(tab.id),
    })
    instance.current = viewer
    // Saved as a file of another type since it opened: it goes on being written as that one.
    const moved = () => {
      const now = useWorkspace.getState().tabs.find((t) => t.id === tab.id)?.path
      return now && now !== tab.path ? now : undefined
    }
    const unregister = registerEditor(tab.id, {
      getBytes: (to) => viewer.getBytes(to ?? moved()),
      prepareSave: () => viewer.finish(),
      commitPending: async () => viewer.finish(),
      busy: () => viewer.typing(),
      committedBytes: () => viewer.getBytes(moved()),
      preview: viewer.preview,
      // How it's drawn: the previews up to 1.2.0, on white paper, are drawn again.
      previewKey: () => '2',
      pictureTarget: () => viewer.pictureTarget(),
      encodePicture: (format) => viewer.encodePicture(format),
      find: () => {
        setFindFocus((n) => n + 1)
        if (findOpenNow.current) return
        setFindOpen(true)
        // The bar comes back with its last query: show its matches again (and let the picture start reading).
        setFound(viewer.search(findQuery.current, 0))
      },
      zoom: (direction) => viewer.zoom(direction),
      print: () => viewer.print(),
      actions: { 'ocr-document': () => viewer.recognizeText() },
    })
    useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
    documentReady(tab.id)
    return () => {
      unregister()
      viewer.destroy()
      instance.current = null
    }
    // The tab remounts with a new loadId (see EditorSlot) when its bytes change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    instance.current?.setActive(active)
    if (!active) return
    return registerActiveEditorFocus(() => instance.current?.focus())
  }, [active])

  const search = (step: 1 | -1 | 0) => {
    const viewer = instance.current
    if (viewer) setFound(viewer.search(findQuery.current, step))
  }

  return (
    <div className="img-editor">
      <div className="img-editor-host" ref={host} />
      {(tab.dirty || tab.savedFrom) && <ConvertedNote tab={tab} />}
      <FindBar
        open={findOpen}
        onClose={() => {
          setFindOpen(false)
          // The bar keeps the query for next time; the highlights go.
          instance.current?.search('', 0)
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
    </div>
  )
}
