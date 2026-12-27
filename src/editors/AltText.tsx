import { useEffect, useRef, useState } from 'react'
import { Section, Switch, TextArea } from '../components/ui'
import type { AltText } from '../engine/alt'
import { BlockRow } from './blocks'

/** How long after the last key the document gets what was typed. */
const PAUSE = 500

/** The alt text of what's selected, in the inspector of all three Office editors. */
export function AltTextSection({ alt, open = true, onChange }: { alt: AltText; open?: boolean; onChange: (alt: AltText) => void }) {
  const [draft, setDraft] = useState(alt.text)
  const timer = useRef(0)
  const typed = useRef(draft)
  typed.current = draft
  // Undo, or someone else, changed it. Not what comes back from typing, whose spaces at the end are gone.
  useEffect(() => {
    if (alt.text !== typed.current.trim()) setDraft(alt.text)
  }, [alt.text])
  useEffect(() => () => window.clearTimeout(timer.current), [])
  const commit = () => {
    window.clearTimeout(timer.current)
    if (!alt.decorative && typed.current.trim() !== alt.text) onChange({ text: typed.current, decorative: false })
  }
  const latest = useRef(commit)
  latest.current = commit
  return (
    <Section title="Alt text" collapsible defaultOpen={open || !!alt.text || alt.decorative}>
      <TextArea
        aria-label="Alt text"
        placeholder="Describe it for someone who can’t see it"
        value={draft}
        disabled={alt.decorative}
        onChange={(e) => {
          setDraft(e.currentTarget.value)
          window.clearTimeout(timer.current)
          timer.current = window.setTimeout(() => latest.current(), PAUSE)
        }}
        // Clicking elsewhere takes the keyboard before it selects something else.
        onBlur={commit}
      />
      <BlockRow end={<Switch label="Decorative" checked={alt.decorative} onChange={(decorative) => onChange({ text: '', decorative })} />}>Decorative</BlockRow>
    </Section>
  )
}
