// Asks for a protected file's password, where its document will be.

import './share.css'
import { useEffect, useId, useRef, useState } from 'react'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../lib/editorFocus'
import { Button, TextField } from './ui'

export function PasswordPrompt({ what, name, active, retry, busy, onSubmit }: { what: string; name: string; active: boolean; retry: boolean; busy?: boolean; onSubmit: (password: string) => void }) {
  const id = useId()
  const [value, setValue] = useState('')
  const formRef = useRef<HTMLFormElement>(null)
  useEffect(() => {
    if (!active) return
    const focus = () => formRef.current?.querySelector<HTMLInputElement>('input')?.focus()
    if (canAutoFocusEditor()) focus()
    return registerActiveEditorFocus(focus)
  }, [active])
  return (
    <div className="center-state">
      <form
        ref={formRef}
        className="dialog share-join"
        aria-labelledby={`${id}title`}
        onSubmit={(e) => {
          e.preventDefault()
          if (!busy) onSubmit(value)
        }}
      >
        <div className="dialog-text">
          <h2 id={`${id}title`}>This {what} has a password</h2>
          <p>Type it to open “{name}”.</p>
        </div>
        <div className="share-body">
          <TextField type="password" placeholder="Password" aria-label="Password" aria-invalid={retry || undefined} aria-describedby={retry ? `${id}wrong` : undefined} value={value} onChange={(e) => setValue(e.currentTarget.value)} />
          {retry && (
            <p id={`${id}wrong`} className="share-error" role="alert">
              That password didn’t work. Try again.
            </p>
          )}
        </div>
        <div className="dialog-actions">
          <Button variant="primary" type="submit" disabled={busy}>
            Unlock
          </Button>
        </div>
      </form>
    </div>
  )
}
