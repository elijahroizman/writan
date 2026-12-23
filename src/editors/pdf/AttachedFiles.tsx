// The files attached to a PDF, to the document itself or to marks on its pages: a portfolio is a
// PDF with little else. Those on marks are found by the page check that runs after opening
// (PageTextStats), so listing them reads nothing more when a PDF has none.

import { Download, FileText, Paperclip } from 'lucide-react'
import { useEffect, useState } from 'react'
import { IconButton } from '../../components/ui'
import { kindFromPath } from '../../lib/kinds'
import * as platform from '../../lib/platform'
import { kindEnabled } from '../../state/plugins'
import { isOwnFile, saveNear, useWorkspace, type DocTab } from '../../state/workspace'
import { Priority } from './engine/client'
import type { AttachedFile } from './engine/protocol'
import type { DocStore } from './engine/store'

export function formatBytes(n: number) {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`
  return `${(n / 1024 / 1024).toFixed(1)} MB`
}

/** The attachment's own name, without any folders a PDF may put before it. */
const fileName = (file: AttachedFile) => file.name.split(/[\\/]/).pop()?.trim() || 'Attachment'

/** Whether Writan opens this kind of file itself. Anything else is saved, for another app to open. */
export const opensHere = (file: AttachedFile) => {
  const kind = kindFromPath(fileName(file))
  return !!kind && kindEnabled(kind)
}

/** Ask where the file goes, and write it there, but never over the PDF it's from. */
async function saveBytes(file: AttachedFile, bytes: Uint8Array, tab: DocTab) {
  const path = await platform.pickAnyPath(fileName(file), saveNear(tab))
  if (!path) return
  if (await isOwnFile(tab, path)) await platform.showMessage('An attached file can’t replace the PDF you have open. Choose another name for it.', 'Nothing was saved')
  else await platform.writeFile(path, bytes)
}

/** Open an attached file in a new tab, when Writan reads its kind; otherwise ask where to save it. */
export async function openAttached(store: DocStore, file: AttachedFile, tab: DocTab) {
  try {
    const bytes = new Uint8Array(await store.engine.call('attachment', [file], { priority: Priority.action }))
    if (opensHere(file) && useWorkspace.getState().openUnsaved(bytes, fileName(file), { near: saveNear(tab) })) return
    await saveBytes(file, bytes, tab)
  } catch (err) {
    await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t open the attached file')
  }
}

/** Ask where to save an attached file, and save it there. */
export async function saveAttached(store: DocStore, file: AttachedFile, tab: DocTab) {
  try {
    const bytes = new Uint8Array(await store.engine.call('attachment', [file], { priority: Priority.action }))
    await saveBytes(file, bytes, tab)
  } catch (err) {
    await platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t save the attached file')
  }
}

/** The attached files: the document's own (`own` is how many), then those on `marks`, in page order. `pageOf` gives a page's number from its key. */
export function AttachedFiles({ store, own, marks, pageOf, tab }: { store: DocStore; own: number; marks: AttachedFile[]; pageOf: (key: number) => number; tab: DocTab }) {
  const [ownFiles, setOwnFiles] = useState<AttachedFile[] | null>(null)
  useEffect(() => {
    if (!own) return
    let live = true
    store.engine
      .call('attachments', [], { priority: Priority.text })
      .then((f) => live && setOwnFiles(f))
      .catch(() => live && setOwnFiles([]))
    return () => {
      live = false
    }
  }, [store, own])

  const files = own ? ownFiles && [...ownFiles, ...marks] : marks
  if (!files) return null
  if (!files.length) return <p className="ed-empty">No attached files</p>
  return (
    <ul className="pdf-files" aria-label="Attached files">
      {files.map((f, i) => {
        const name = fileName(f)
        const where = f.key !== undefined ? `On page ${pageOf(f.key) + 1}` : ''
        const size = f.size !== undefined ? formatBytes(f.size) : ''
        const here = opensHere(f)
        return (
          <li key={i} className="pdf-file">
            <button
              type="button"
              className="pdf-file-open"
              title={[name, f.description, here ? 'Open in a new tab' : 'Writan can’t open this kind of file: save it to open it in another app'].filter(Boolean).join('\n')}
              onClick={() => void openAttached(store, f, tab)}
            >
              {f.key !== undefined ? <Paperclip size={14} aria-hidden /> : <FileText size={14} aria-hidden />}
              <span className="pdf-file-name">{name}</span>
              <span className="pdf-file-meta">{[size, where].filter(Boolean).join(' · ')}</span>
            </button>
            <IconButton label={`Save ${name}…`} size="sm" onClick={() => void saveAttached(store, f, tab)}>
              <Download size={14} />
            </IconButton>
          </li>
        )
      })}
    </ul>
  )
}
