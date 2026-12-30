import { Link } from 'lucide-react'
import { useEffect, useState } from 'react'
import { Button, TextField } from '../components/ui'

/** A box for an address, with a button that puts it in and, once there's one, a button that takes it out. */
export function UrlField({ placeholder, submitLabel, initial = '', autoFocus = false, onSubmit, onClear, onCancel }: { placeholder: string; submitLabel: string; initial?: string; autoFocus?: boolean; onSubmit: (url: string) => void; onClear?: () => void; onCancel?: () => void }) {
  const [value, setValue] = useState(initial)
  const [busy, setBusy] = useState(false)
  useEffect(() => setValue(initial), [initial])
  const submit = async () => {
    if (!value.trim()) return
    setBusy(true)
    try {
      await onSubmit(value.trim())
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="url-field">
      <TextField
        icon={<Link size={13} className="faint" />}
        value={value}
        placeholder={placeholder}
        autoFocus={autoFocus}
        onChange={(e) => setValue(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key !== 'Enter') return
          // Or the same press answers the message that says what's wrong with it.
          e.preventDefault()
          void submit()
        }}
      />
      <div className="row">
        <Button variant="primary" disabled={!value.trim() || busy} onClick={() => void submit()}>
          {busy ? 'Adding…' : submitLabel}
        </Button>
        {onClear && initial && <Button onClick={onClear}>Remove</Button>}
        {onCancel && <Button onClick={onCancel}>Cancel</Button>}
      </div>
    </div>
  )
}
