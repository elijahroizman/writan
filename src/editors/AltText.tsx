import { useEffect, useRef, useState } from 'react'
import { Section, Switch, TextArea } from '../components/ui'
import type { AltText } from '../engine/alt'
import { BlockRow } from './blocks'

/** How long after the last key the document gets what was typed. */
const PAUSE = 500

/** What puts in each section's text. */
const unfinished = new Set<() => void>()
/** Puts in alt text typed a moment ago, before its document is saved or closed. */
export const finishAltText = () => unfinished.forEach((finish) => finish())

/** The alt text of what's selected, in the inspector of all three Office editors. */
export function AltTextSection({ alt, open = true, decorates = true, onChange }: { alt: AltText; open?: boolean; decorates?: boolean; onChange: (alt: AltText) => void }) {
  const [draft, setDraft] = useState(alt.text)
  const timer = useRef(0)
  const pending = useRef(false)
  const typed = useRef(draft)
  typed.current = draft
  // Undo, or someone else, changed it. Not what comes back from typing, whose spaces at the end are gone.
  useEffect(() => {
    if (!pending.current && alt.text !== typed.current.trim()) setDraft(alt.text)
  }, [alt.text])
  const commit = () => {
    window.clearTimeout(timer.current)
    if (!pending.current) return
    pending.current = false
    if (!alt.decorative && typed.current.trim() !== alt.text) onChange({ text: typed.current, decorative: false })
  }
  const latest = useRef(commit)
  latest.current = commit
  useEffect(() => {
    const finish = () => latest.current()
    unfinished.add(finish)
    return () => {
      finish()
      unfinished.delete(finish)
    }
  }, [])
  return (
    <Section title="Alt text" collapsible defaultOpen={open || !!alt.text || alt.decorative}>
      <TextArea
        aria-label="Alt text"
        placeholder="Describe it for someone who can’t see it"
        value={draft}
        disabled={alt.decorative}
        onChange={(e) => {
          setDraft(e.currentTarget.value)
          typed.current = e.currentTarget.value
          pending.current = true
          window.clearTimeout(timer.current)
          timer.current = window.setTimeout(() => latest.current(), PAUSE)
        }}
        // Clicking elsewhere takes the keyboard before it selects something else.
        onBlur={() => {
          commit()
          if (!typed.current.trim()) setDraft('')
        }}
      />
      {decorates && <BlockRow end={<Switch label="Decorative" checked={alt.decorative} onChange={(decorative) => onChange({ text: '', decorative })} />}>Decorative</BlockRow>}
    </Section>
  )
}
