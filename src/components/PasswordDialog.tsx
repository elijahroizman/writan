// Password… in the command palette: gives the Office document in front a password, or changes or removes the one it
// has. That saves the file (lib/protection.ts).

import './share.css'
import { useEffect, useState } from 'react'
import { setPassword } from '../lib/protection'
import { usePasswordDialog } from '../state/modals'
import { useWorkspace } from '../state/workspace'
import { Button, Modal, TextField } from './ui'

/** The most Office takes. */
const MAX_PASSWORD = 255

const close = () => usePasswordDialog.setState({ tabId: null })

export function PasswordDialog() {
  const tabId = usePasswordDialog((s) => s.tabId)
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === tabId))
  const [password, setValue] = useState('')
  const [again, setAgain] = useState('')
  const [differ, setDiffer] = useState(false)

  // The tab closed underneath it.
  useEffect(() => {
    if (!tab) close()
  }, [tab])

  if (!tab) return null
  const has = tab.password !== undefined
  // The save may have questions of its own, which go where this was.
  const save = (to: string | null) => {
    close()
    void setPassword(tab.id, to)
  }
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={close}>
      <form
        className="dialog share-join"
        role="dialog"
        aria-modal="true"
        aria-labelledby="password-title"
        aria-describedby="password-why"
        onSubmit={(e) => {
          e.preventDefault()
          if (!password) return
          if (password !== again) return setDiffer(true)
          save(password)
        }}
      >
        <div className="dialog-text">
          <h2 id="password-title">{has ? `Change the password of “${tab.title}”` : `Set a password for “${tab.title}”`}</h2>
          <p id="password-why">Anyone who opens the file has to type it, in Office too. If you forget it, nobody can open the file. Writan saves the file now.</p>
        </div>
        <div className="share-body">
          <TextField type="password" placeholder="New password" aria-label="New password" autoFocus autoComplete="new-password" maxLength={MAX_PASSWORD} value={password} onChange={(e) => (setValue(e.currentTarget.value), setDiffer(false))} />
          <TextField type="password" placeholder="Type it again" aria-label="Type it again" autoComplete="new-password" maxLength={MAX_PASSWORD} value={again} onChange={(e) => (setAgain(e.currentTarget.value), setDiffer(false))} />
          {differ && (
            <p className="share-error" role="alert">
              The two passwords aren’t the same.
            </p>
          )}
        </div>
        <div className="dialog-actions">
          {has && (
            <Button variant="danger" onClick={() => save(null)}>
              Remove password
            </Button>
          )}
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={!password || !again}>
            {has ? 'Change' : 'Set password'}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
