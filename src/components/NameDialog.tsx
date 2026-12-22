import { useEffect, useRef, useState, type FormEvent } from 'react'
import { answerName, MAX_NAME, useName } from '../state/name'
import { useSetup } from '../state/setup'
import { Button, Modal, TextField } from './ui'

/** Asks for the person's name the first time something needs it (`askName`). It waits for the welcome screen. */
export function NameDialog() {
  const why = useName((s) => s.asking)
  const setup = useSetup((s) => s.open)
  return why && !setup ? <Ask why={why} /> : null
}

function Ask({ why }: { why: string }) {
  const [name, setName] = useState('')
  const box = useRef<HTMLFormElement>(null)
  useEffect(() => {
    const before = document.activeElement
    box.current?.querySelector('input')?.focus()
    // Heard before anything under the dialog, so Escape closes only this and Tab stays in it.
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Tab') {
        const fields = [...(box.current?.querySelectorAll<HTMLElement>('input, button:not(:disabled)') ?? [])]
        const at = fields.indexOf(document.activeElement as HTMLElement)
        e.preventDefault()
        fields.at((at + (e.shiftKey ? -1 : 1)) % fields.length)?.focus()
        return
      }
      if (e.key !== 'Escape' || e.isComposing) return
      e.preventDefault()
      e.stopImmediatePropagation()
      answerName(null)
    }
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      if (before instanceof HTMLElement && before.isConnected) before.focus({ preventScroll: true })
    }
  }, [])
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (name.trim()) answerName(name)
  }
  return (
    <Modal placement="top" dim="light" layer="dialog" onClose={() => answerName(null)}>
      <form ref={box} className="dialog" role="dialog" aria-modal="true" aria-labelledby="name-title" aria-describedby="name-why" onSubmit={submit}>
        <div className="dialog-text">
          <h2 id="name-title">What’s your name?</h2>
          <p id="name-why">{why} You can change it in Settings.</p>
        </div>
        <TextField aria-label="Your name" placeholder="Your name" autoComplete="name" maxLength={MAX_NAME} value={name} onChange={(e) => setName(e.currentTarget.value)} />
        <div className="dialog-actions">
          <Button onClick={() => answerName(null)}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={!name.trim()}>
            Continue
          </Button>
        </div>
      </form>
    </Modal>
  )
}
