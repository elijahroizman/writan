import { type ChangeEvent, useEffect, useRef, useState } from 'react'
import { Section, Switch, TextArea } from '../components/ui'
import type { AltText } from '../engine/alt'
import { BlockRow } from './blocks'
import { useTabbedSidebars } from '../state/settings'

/** How long after the last key the document gets what was typed. */
const PAUSE = 500

/** What puts in each section's text. */
const unfinished = new Set<() => void>()
/** Puts in alt text, or a control's title, typed a moment ago, before its document is saved or closed. */
export const finishAltText = () => unfinished.forEach((finish) => finish())

/** For a text field whose text goes in the document a moment after it's typed, once the field is left, or when the document is saved. */
export function useTyped(value: string, onChange: (text: string) => void) {
  const [draft, setDraft] = useState(value)
  const timer = useRef(0)
  const pending = useRef(false)
  const typed = useRef(draft)
  typed.current = draft
  // Undo, or someone else, changed it. Not what comes back from typing, whose spaces at the end are gone.
  useEffect(() => {
    if (!pending.current && value !== typed.current.trim()) setDraft(value)
  }, [value])
  const commit = () => {
    window.clearTimeout(timer.current)
    if (!pending.current) return
    pending.current = false
    if (typed.current.trim() !== value) onChange(typed.current)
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
  return {
    value: draft,
    onChange: (e: ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => {
      setDraft(e.currentTarget.value)
      typed.current = e.currentTarget.value
      pending.current = true
      window.clearTimeout(timer.current)
      timer.current = window.setTimeout(() => latest.current(), PAUSE)
    },
    // Clicking elsewhere takes the keyboard before it selects something else.
    onBlur: () => {
      commit()
      if (!typed.current.trim()) setDraft('')
    },
  }
}

/** The alt text of what's selected, in the inspector of all three Office editors. */
export function AltTextSection({ alt, open = true, decorates = true, onChange }: { alt: AltText; open?: boolean; decorates?: boolean; onChange: (alt: AltText) => void }) {
  const tabbed = useTabbedSidebars()
  const typed = useTyped(alt.text, (text) => !alt.decorative && onChange({ text, decorative: false }))
  return (
    <Section title="Alt text" collapsible={!tabbed} defaultOpen={tabbed || open || !!alt.text || alt.decorative}>
      <TextArea
        aria-label="Alt text"
        placeholder="Describe it for someone who can’t see it"
        disabled={alt.decorative}
        {...typed}
      />
      {decorates && <BlockRow end={<Switch label="Decorative" checked={alt.decorative} onChange={(decorative) => onChange({ text: '', decorative })} />}>Decorative</BlockRow>}
    </Section>
  )
}
