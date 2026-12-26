// Asks for a protected file's password, where its document will be.

import './password-prompt.css'
import { useEffect, useRef, useState } from 'react'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../lib/editorFocus'
import { Button, TextField } from './ui'

export function PasswordPrompt({ title, active, retry, busy, onSubmit }: { title: string; active: boolean; retry: boolean; busy?: boolean; onSubmit: (password: string) => void }) {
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
        className="box password-box"
        onSubmit={(e) => {
          e.preventDefault()
          if (!busy) onSubmit(value)
        }}
      >
        <h3>{title}</h3>
        {retry && <p role="alert">That password didn’t work. Try again.</p>}
        <TextField type="password" placeholder="Password" aria-label="Password" value={value} onChange={(e) => setValue(e.currentTarget.value)} />
        <Button variant="primary" type="submit" disabled={busy}>
          Unlock
        </Button>
      </form>
    </div>
  )
}
