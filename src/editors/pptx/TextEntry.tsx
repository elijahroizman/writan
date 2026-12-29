import { useEffect, useState } from 'react'
import { TextField } from '../../components/ui'

/** A text field that commits on Enter or when it's left. A `caption` shows in it, before the text. */
export function TextEntry({
  label,
  caption,
  value,
  numeric,
  commit,
  onPaste,
}: {
  label: string
  caption?: string
  value: string
  numeric?: boolean
  commit: (text: string) => void
  onPaste?: (e: React.ClipboardEvent) => void
}) {
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  return (
    <TextField
      aria-label={label}
      label={caption}
      placeholder={numeric || caption ? '' : label}
      value={draft}
      inputMode={numeric ? 'decimal' : undefined}
      onPaste={onPaste}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onKeyDown={(e) => {
        if (e.key === 'Escape') e.currentTarget.value = value
        if (e.key === 'Enter' || e.key === 'Escape' || ((e.metaKey || e.ctrlKey) && e.key === 's')) e.currentTarget.blur()
      }}
      onBlur={(e) => {
        const next = numeric ? e.currentTarget.value.trim() : e.currentTarget.value
        setDraft(value)
        if (next !== value && (!numeric || !next || Number.isFinite(Number(next)))) commit(next)
      }}
    />
  )
}
