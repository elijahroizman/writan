// What a document lets people do with it: Word's Restrict Editing, with its optional password. In the inspector's Comments
// section, under Track changes.

import { useState } from 'react'
import { Button, Checkbox, Hint, Modal, SelectField, TextField } from '../../components/ui'
import type { Restriction as Kind, WordEngine } from '../../engine/word/engine'
import { useDocxEditor, useWordSelector } from '../../engine/word/react'
import { base64ToBytes, bytesToBase64 } from '../../lib/base64'
import { useCommands } from './useCommands'

const KINDS: { value: Kind | ''; label: string }[] = [
  { value: '', label: 'Change anything' },
  { value: 'trackedChanges', label: 'Only track changes' },
  { value: 'comments', label: 'Only comment' },
  { value: 'forms', label: 'Only fill in forms' },
  { value: 'readOnly', label: 'Only read' },
]
/** What Word hashes a password with, and how often. */
const ALGORITHM = 'SHA-512'
const TIMES = 100_000

export function Restriction() {
  const editor = useDocxEditor()
  const kind = useWordSelector((e) => e.state.restriction?.kind ?? '', '')
  const [to, setTo] = useState<Kind | '' | null>(null)
  const ready = useCommands('Writan couldn’t change what people can do')
  if (!editor) return null
  const pick = (next: Kind | '') =>
    void ready(() => {
      // There's nothing to ask to let everyone do everything again.
      if (!next && !editor.state.restriction?.password) return void editor.run({ cmd: 'restrict', draft: {} })
      setTo(next)
    })
  return (
    <>
      <SelectField label="People can" value={kind} options={KINDS} onChange={(v) => pick(v as Kind | '')} />
      {to !== null && <RestrictionDialog editor={editor} to={to} onClose={() => (setTo(null), editor.focus())} />}
    </>
  )
}

function RestrictionDialog({ editor, to, onClose }: { editor: WordEngine; to: Kind | ''; onClose: () => void }) {
  const [locked] = useState(() => !!editor.state.restriction?.password)
  const [old, setOld] = useState('')
  const [password, setPassword] = useState('')
  const [again, setAgain] = useState('')
  const [except, setExcept] = useState(false)
  const [wrong, setWrong] = useState('')
  const [busy, setBusy] = useState(false)
  const typing = (set: (text: string) => void) => (e: React.ChangeEvent<HTMLInputElement>) => (set(e.currentTarget.value), setWrong(''))
  const canExcept = (to === 'readOnly' || to === 'comments') && editor.state.hasSelection

  const save = async () => {
    if (password && password !== again) return setWrong('The two passwords aren’t the same.')
    setBusy(true)
    try {
      const { restrictionHash } = await import('../../engine/crypt/client')
      const check = JSON.parse(editor.doc.passwordCheck() ?? 'null') as { hash: string; salt: string; spins: number; algorithm: string } | null
      if (check) {
        const salt = base64ToBytes(check.salt)
        const right = async (plain: boolean) => {
          const hash = await restrictionHash(old, salt, check.algorithm, check.spins, plain)
          return hash && bytesToBase64(hash) === check.hash
        }
        if (!(await right(false)) && !(await right(true))) return setWrong('That isn’t the password.')
      }
      const salt = crypto.getRandomValues(new Uint8Array(16))
      const hash = to && password ? await restrictionHash(password, salt, ALGORITHM, TIMES) : null
      if (editor.disposed) return
      editor.run({ cmd: 'restrict', draft: { kind: to || null, except: canExcept && except, ...(hash ? { hash: bytesToBase64(hash), salt: bytesToBase64(salt), spins: TIMES } : {}) } })
      onClose()
    } catch {
      setWrong('Writan couldn’t work with that password. Try again.')
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog style-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="restriction-title"
        onSubmit={(e) => {
          e.preventDefault()
          if (!busy) void save()
        }}
      >
        <div className="dialog-text">
          <h2 id="restriction-title">{to ? `People can ${KINDS.find((k) => k.value === to)!.label.toLowerCase()}` : 'Take the restriction off'}</h2>
          {to && <p>Word and Writan hold people to this. The file isn’t encrypted, so other apps may not.</p>}
        </div>
        <div className="style-fields">
          {locked && <TextField type="password" label="Current password" autoFocus autoComplete="off" maxLength={255} value={old} onChange={typing(setOld)} />}
          {to && (
            <>
              <TextField type="password" label="Password (optional)" autoFocus={!locked} autoComplete="new-password" maxLength={255} value={password} onChange={typing(setPassword)} />
              {password && <TextField type="password" label="Type it again" autoComplete="new-password" maxLength={255} value={again} onChange={typing(setAgain)} />}
            </>
          )}
          {canExcept && <Checkbox label="The selected text can still be edited" checked={except} onChange={setExcept} />}
          {wrong && <Hint as="p">{wrong}</Hint>}
        </div>
        <div className="dialog-actions">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={busy || (locked && !old)}>
            {to ? 'Restrict' : 'Take off'}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
