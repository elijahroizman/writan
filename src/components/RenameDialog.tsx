// Rename… in the menu of a tab, or of a file on Home: another name for a document's file, or for a tab
// that hasn't got one yet (`rename` in state/workspace.ts).

import './share.css'
import { useEffect, useState, type FormEvent } from 'react'
import { stripExtension } from '../lib/kinds'
import { basename } from '../lib/platform'
import { useRenaming } from '../state/modals'
import { useWorkspace } from '../state/workspace'
import { Button, Modal, Spinner, TextField } from './ui'

const close = () => useRenaming.setState({ on: null })

export function RenameDialog({ on }: { on: { path: string } | { tabId: string } }) {
  // As it was when this opened: the tab has the new name before this closes.
  const [was] = useState(() => ('path' in on ? stripExtension(basename(on.path)) : (useWorkspace.getState().tabs.find((t) => t.id === on.tabId)?.title ?? '')))
  const [name, setName] = useState(was)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  // The tab closed underneath it.
  const gone = useWorkspace((s) => 'tabId' in on && !s.tabs.some((t) => t.id === on.tabId))
  useEffect(() => {
    if (gone) close()
  }, [gone])

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!name.trim() || busy) return
    setBusy(true)
    setFailed(null)
    try {
      await useWorkspace.getState().rename(on, name)
      close()
    } catch (err) {
      setFailed(String((err as Error)?.message ?? err).replace('__WRITAN_OFFLINE__', '').trim())
      setBusy(false)
    }
  }
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape={!busy} onClose={() => !busy && close()}>
      <form className="dialog share-join" role="dialog" aria-modal="true" aria-labelledby="rename-title" onSubmit={(e) => void submit(e)}>
        <div className="dialog-text">
          <h2 id="rename-title">Rename “{was}”</h2>
        </div>
        <div className="share-body">
          <TextField aria-label="Name" autoFocus onFocus={(e) => e.currentTarget.select()} maxLength={200} value={name} onChange={(e) => (setName(e.currentTarget.value), setFailed(null))} />
          {failed && (
            <p className="share-error" role="alert">
              {failed}
            </p>
          )}
        </div>
        <div className="dialog-actions">
          <Button disabled={busy} onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" disabled={busy || !name.trim()}>
            {busy ? <Spinner size={14} /> : 'Rename'}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
