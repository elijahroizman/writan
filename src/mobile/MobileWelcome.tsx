// First launch on a phone or tablet: the name people see when you edit together, and whether to
// send anonymous usage data. The desktop's onboarding (components/Setup.tsx) is about agents,
// shortcuts and default apps on a computer, none of which a phone has.
import { useState } from 'react'
import './mobile.css'
import { displayName, setDisplayName } from '../collab/session'
import { Logo } from '../components/ui'
import { analyticsShownOn, setAnalytics, useAnalytics } from '../state/analytics'
import { useSetup } from '../state/setup'
import { useLightTheme } from './store'

export default function MobileWelcome() {
  const [name, setName] = useState(displayName)
  const choice = useAnalytics((s) => s.choice)
  const light = useLightTheme()
  const [usage, setUsage] = useState(() => analyticsShownOn(choice))
  const start = () => {
    ;(document.activeElement as HTMLElement | null)?.blur?.()
    if (name.trim()) setDisplayName(name.trim())
    setAnalytics(usage)
    useSetup.getState().finish()
  }
  return (
    // A form, so Start and the keyboard's Done both submit it.
    <form
      className="m-welcome"
      role="dialog"
      aria-label="Welcome to Writan"
      onSubmit={(e) => {
        e.preventDefault()
        start()
      }}
    >
      <div className="m-welcome-hero">
        <Logo size={92} variant={light ? 'light' : 'dark'} />
        <h1>Writan</h1>
        <p>Word, PowerPoint, Excel, PDF and Markdown. On your phone, offline, with no account.</p>
      </div>
      <div className="m-welcome-fields">
        <label className="m-row">
          <span>Your name</span>
          <input value={name} placeholder="How others see you" autoComplete="name" autoCapitalize="words" enterKeyHint="done" onChange={(e) => setName(e.target.value)} />
        </label>
        <p className="m-hint">People see it when you edit a document together.</p>
        <label className="m-row">
          <span>Send anonymous usage data</span>
          <input type="checkbox" role="switch" className="m-switch" checked={usage} onChange={(e) => setUsage(e.target.checked)} />
        </label>
        <p className="m-hint">File types and timings only. Never your documents, file names or anything you type.</p>
      </div>
      {/* Pressing Start mustn't first move the focus: that would close the keyboard, move the
          button and lose the tap. */}
      <button type="submit" className="m-welcome-start" onPointerDown={(e) => e.preventDefault()}>
        Start
      </button>
    </form>
  )
}
