import { FolderOpen, ImagePlus } from 'lucide-react'
import { useEffect } from 'react'
import { takerAt } from '../lib/pictureDrops'
import * as platform from '../lib/platform'
import { useWorkspace } from '../state/workspace'

/** Files dropped on the window: by their paths in the app, and as files in a browser. */
interface Opens {
  paths(paths: string[]): void
  files(files: File[]): void
}

/**
 * Files dragged onto the window, and what shows meanwhile. Pictures dropped on a document that takes
 * them go into it, and everything else goes to `open`. Without `open`, the rest is left to the browser.
 */
export function FileDrops({ open }: { open?: Opens }) {
  const hover = useWorkspace((s) => s.dropHover)
  const into = useWorkspace((s) => s.dropInto)

  useEffect(() => {
    const { setDropHover } = useWorkspace.getState()
    if (platform.isTauri) {
      const stop = platform.onFileDrop(
        (paths, { x, y }) => {
          const taker = takerAt(paths, x, y)
          if (taker) taker.take(() => platform.readPictures(paths), x, y)
          else open?.paths(paths)
        },
        (at) => setDropHover(!!at, at && takerAt(at.paths, at.x, at.y)?.into),
      )
      return () => void stop.then((f) => f())
    }
    const over = (e: DragEvent) => {
      if (!e.dataTransfer?.types.includes('Files')) return
      // Their names come only with the drop. Until then there are their types.
      const types = Array.from(e.dataTransfer.items, (i) => i.type)
      const into = takerAt(types, e.clientX, e.clientY)?.into
      if (!into && !open) return setDropHover(false)
      e.preventDefault()
      setDropHover(true, into)
    }
    const leave = (e: DragEvent) => {
      if (!e.relatedTarget) setDropHover(false)
    }
    const drop = (e: DragEvent) => {
      setDropHover(false)
      const files = Array.from(e.dataTransfer?.files ?? [])
      if (!files.length) return
      const taker = takerAt(files.map((f) => f.type || f.name), e.clientX, e.clientY)
      if (!taker && !open) return
      e.preventDefault()
      if (taker) taker.take(async () => files, e.clientX, e.clientY)
      else open?.files(files)
    }
    window.addEventListener('dragover', over)
    window.addEventListener('dragleave', leave)
    window.addEventListener('drop', drop)
    return () => {
      window.removeEventListener('dragover', over)
      window.removeEventListener('dragleave', leave)
      window.removeEventListener('drop', drop)
    }
  }, [open])

  // The outline is the page's own, so it scrolls and zooms with it.
  useEffect(() => {
    into?.setAttribute('data-drop-into', '')
    return () => into?.removeAttribute('data-drop-into')
  }, [into])

  if (!hover) return null
  const Icon = into ? ImagePlus : FolderOpen
  return (
    <div className="drop-label">
      <Icon size={16} strokeWidth={1.75} />
      {into ? 'Drop to add here' : 'Drop to open'}
    </div>
  )
}
