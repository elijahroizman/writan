import '../components/settings.css'
// The web build's whole app (npm run build:web): someone opens a link to a document shared from
// Writan and edits it in their browser, with no download. One link is one document, and each
// browser tab is its own. It's the app's editors and sharing with the rest left out: no tabs,
// Home, Settings, new files, plugins or AI agents. The onboarding asks two things, a name and
// usage analytics, and cookies remember both (cookies.ts).
//
// The link is https://<version>.writan.pages.dev/#<code>: the code the person sharing sees in
// their Share panel, joined through the same directory and connection as the app's Join. A test
// can give a standalone relay's invite instead (#ws://…/v1/<session>?token=…).

import { Download, FileDown, FileWarning } from 'lucide-react'
import { lazy, Suspense, useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { Dialogs } from '../components/Dialogs'
import { EditorSlot } from '../components/EditorSlot'
import { ShareButton, ShareFaces } from '../components/ShareButton'
import { Button, CenterState, KindIcon, LinkButton, Logo, Spinner, Switch, TextField } from '../components/ui'
import { LostChanges } from '../collab/LostChanges'
import { engineOf, join, SHAREABLE, useCollab } from '../collab/session'
import { parseCode, parseInvite } from '../collab/transport'
import { onWebWaiting } from '../collab/webJoin'
import { kindOf, roundMs, type WebDownloadPlace, type WebJoinFailure } from '../lib/analytics/events'
import { startAnalytics } from '../lib/analytics/usage'
import { download } from '../lib/platform'
import { KINDS } from '../lib/kinds'
import { analyticsShownOn, flushAnalytics, setAnalytics, track, useAnalytics } from '../state/analytics'
import type { Scope } from '../state/shortcuts'
import { engineKeysOf, keysFromEvent, movedBuiltIn, shortcutFor } from '../state/shortcuts'
import { useRenderReport } from '../state/renderReport'
import { getEditor, useWorkspace } from '../state/workspace'
import { ANALYTICS_COOKIE, getCookie, NAME_COOKIE, setCookie } from './cookies'
import './web.css'

const RenderReportDialog = lazy(() => import('../components/RenderReportDialog').then((m) => ({ default: m.RenderReportDialog })))

export const RELEASES_URL = 'https://github.com/elijahroizman/writan/releases'
const PRIVACY_URL = 'https://github.com/elijahroizman/writan/blob/main/PRIVACY.md'

/** What the link asks to join: six digits, or in test builds a relay's invite. */
function targetFromHash(): string | null {
  const raw = location.hash.replace(/^#/, '').trim()
  if (!raw) return null
  const code = parseCode(raw)
  if (code) return code
  if (!import.meta.env.DEV && !import.meta.env.VITE_TEST_HOOKS) return null
  try {
    const invite = decodeURIComponent(raw)
    return parseInvite(invite) ? invite : null
  } catch {
    return null
  }
}

/** The name and the analytics choice, once both are known. */
function remembered(): { name: string } | null {
  const name = getCookie(NAME_COOKIE)?.trim()
  if (!name || getCookie(ANALYTICS_COOKIE) === null) return null
  return { name }
}

function reasonOf(message: string): WebJoinFailure {
  if (/didn.t let you in|denied/i.test(message)) return 'denied'
  if (/expired|new code|isn.t valid/i.test(message)) return 'expired'
  if (/isn.t (being )?shared|no one|nobody|not found|no-session/i.test(message)) return 'no-session'
  if (/too many/i.test(message)) return 'busy'
  if (/can.t open this kind/i.test(message)) return 'unsupported'
  if (/reach|took too long|didn.t answer|closed the connection|connect/i.test(message)) return 'unreachable'
  return 'other'
}

function openReleases(place: WebDownloadPlace) {
  track('web_download_clicked', { place })
  window.open(RELEASES_URL, '_blank', 'noopener')
}

/** Saves the tab's document as it is here, as a file of the person's own. */
async function downloadCopy(tabId: string) {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === tabId)
  const editor = getEditor(tabId)
  if (!tab || !editor) return
  editor.prepareSave?.()
  download(`${tab.title}.${KINDS[tab.kind].extensions[0]}`, await editor.getBytes())
  track('web_copy_downloaded', { kind: kindOf(tab.kind) })
}

function DownloadWritan({ place, primary }: { place: WebDownloadPlace; primary?: boolean }) {
  return (
    <Button variant={primary ? 'primary' : 'default'} className="web-download" onClick={() => openReleases(place)}>
      <Download size={14} /> Download Writan
    </Button>
  )
}

/** The two questions, asked once per browser. */
function Onboarding({ onDone }: { onDone: (name: string) => void }) {
  const [name, setName] = useState(() => getCookie(NAME_COOKIE) ?? '')
  const [analytics, setAnalyticsOn] = useState(() => analyticsShownOn(useAnalytics.getState().choice))
  const [error, setError] = useState<string | null>(null)
  const finish = () => {
    const who = name.trim()
    if (!who) return setError('Type the name others will see.')
    setCookie(NAME_COOKIE, who)
    setAnalytics(analytics)
    onDone(who)
  }
  return (
    <div className="web-center">
      <form
        className="web-card web-onboarding"
        aria-labelledby="web-welcome-title"
        onSubmit={(e) => {
          e.preventDefault()
          finish()
        }}
      >
        <Logo size={48} />
        <h1 id="web-welcome-title">Edit together in Writan</h1>
        <p className="muted">Someone shared a document with you. Two things first, and then you’re in.</p>
        <TextField label="Your name" value={name} placeholder="How others see you" autoFocus maxLength={64} onChange={(e) => setName(e.target.value)} />
        <div className="web-usage">
          <span className="plugin-text">
            <span className="settings-label">Help make Writan better</span>
            <span className="settings-hint">
              Send anonymous usage data, such as which features get used. It never includes your documents or anything in them.{' '}
              <LinkButton onClick={() => window.open(PRIVACY_URL, '_blank', 'noopener')}>What Writan collects</LinkButton>
            </span>
          </span>
          <Switch checked={analytics} onChange={setAnalyticsOn} label="Help make Writan better" />
        </div>
        {error && <p className="share-error">{error}</p>}
        <button type="submit" className="btn primary block">
          Continue
        </button>
      </form>
    </div>
  )
}

/** No code in the link: type the six digits someone sent instead. */
function Landing() {
  const [code, setCode] = useState('')
  const [error, setError] = useState<string | null>(null)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    const parsed = parseCode(code)
    if (!parsed) return setError('A code is six digits, such as 482913.')
    // The hash change reloads, so this joins exactly as opening its link does.
    location.hash = parsed
  }
  return (
    <div className="web-center">
      <div className="web-card">
        <Logo size={48} />
        <h1>Writan</h1>
        <p className="muted">Open the link someone sent you to edit their document with them, right here in your browser.</p>
        <form className="web-code" onSubmit={submit}>
          <label className="web-code-label" htmlFor="web-code-input">
            Have a code instead?
          </label>
          <TextField
            id="web-code-input"
            value={code}
            placeholder="Six-digit code"
            inputMode="numeric"
            autoComplete="one-time-code"
            onChange={(e) => {
              setCode(e.target.value)
              setError(null)
            }}
          />
          {error && <p className="share-error">{error}</p>}
          <Button variant="primary" type="submit" block>
            Join document
          </Button>
        </form>
        <p className="muted">To open, edit and share documents of your own, get the app. It’s free.</p>
        <DownloadWritan place="landing" />
      </div>
    </div>
  )
}

type Phase = { at: 'joining'; asked: boolean } | { at: 'failed'; message: string } | { at: 'open'; tabId: string }

/** The document, once it's here: a slim bar above its editor. */
function Joined({ tabId }: { tabId: string }) {
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === tabId))
  const share = useCollab((s) => s[tabId])
  const reportOpen = useRenderReport((s) => !!s.tabId)
  const live = share?.status === 'live' || share?.status === 'connecting'
  // Leaving removes the share; the host stopping or a connection it can't pick up keeps it, with why.
  const over = !live
  const reconnecting = share?.status === 'connecting' && !!share.message
  const message = reconnecting
    ? share.message
    : share?.status === 'disconnected'
      ? 'Lost the connection to the person sharing. Download a copy to keep your changes.'
      : share
        ? 'Sharing has stopped. This copy is yours now: download a copy to keep it.'
        : 'You left the document. Download a copy to keep it.'
  useEffect(() => {
    if (tab) document.title = `${tab.title} · Writan`
  }, [tab?.title])
  if (!tab) return <CenterState title="The document closed." />
  return (
    <div className="app web-app">
      <header className="titlebar web-bar">
        <Logo size={20} />
        <span className="web-title">
          <KindIcon kind={tab.kind} />
          <span className="web-title-text">{tab.title}</span>
        </span>
        <div className="titlebar-spacer" />
        {live && <ShareFaces />}
        {live && <ShareButton />}
        <Button className="web-report" title="Report a rendering problem with this document" onClick={() => useRenderReport.getState().open(tabId)}>
          <FileWarning size={14} /> <span className="web-label">Looks wrong</span>
        </Button>
        <Button className="web-copy" title="Download a copy of the document as it is here" onClick={() => void downloadCopy(tabId)}>
          <FileDown size={14} /> <span className="web-label">Download a copy</span>
        </Button>
        <DownloadWritan place="top_bar" primary />
      </header>
      {(over || reconnecting) && (
        <div className="collab-banner" role="status">
          <span>{message}</span>
        </div>
      )}
      <div className="app-body">
        <div className="views">
          <EditorSlot tab={tab} active />
        </div>
      </div>
      <LostChanges tabId={tabId} />
      {reportOpen && (
        <Suspense fallback={null}>
          <RenderReportDialog />
        </Suspense>
      )}
    </div>
  )
}

/** The shortcuts the editors need, without the app's menu and tabs: find, zoom, print, and saving as a download. */
function useKeys(tabId: string | null) {
  useEffect(() => {
    if (!tabId) return
    const onKey = (e: KeyboardEvent) => {
      const keys = keysFromEvent(e)
      if (!keys) return
      const kind = useWorkspace.getState().tabs.find((t) => t.id === tabId)?.kind
      const scope: Scope | null = kind === 'docx' || kind === 'pptx' ? kind : null
      const def = shortcutFor(keys, scope)
      const editor = getEditor(tabId)
      const stop = () => {
        e.preventDefault()
        e.stopPropagation()
      }
      if (def?.scope === 'app') {
        const run: Record<string, (() => void) | undefined> = {
          find: editor?.find,
          replace: editor?.replace,
          print: editor?.print ? () => void editor.print?.() : undefined,
          save: () => void downloadCopy(tabId),
          'save-as': () => void downloadCopy(tabId),
          'zoom-in': editor?.zoom ? () => editor.zoom?.('in') : undefined,
          'zoom-out': editor?.zoom ? () => editor.zoom?.('out') : undefined,
          'zoom-reset': editor?.zoom ? () => editor.zoom?.('reset') : undefined,
        }
        const f = run[def.id]
        // Everything else (new tab, close, quit…) stays the browser's.
        if (!f) return
        stop()
        f()
        return
      }
      if (e.target instanceof HTMLElement && e.target.closest('input, textarea, select') && !e.target.closest('[data-engine-input]')) return
      if (def && engineKeysOf(def) !== keys) {
        const action = editor?.actions?.[def.id]
        if (action && action() !== false) stop()
        return
      }
      if (!def && movedBuiltIn(keys, scope)) stop()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [tabId])
}

export default function WebApp() {
  const [who, setWho] = useState(() => remembered()?.name ?? null)
  const firstVisit = useRef(who === null)
  const [target] = useState(targetFromHash)
  const [phase, setPhase] = useState<Phase>({ at: 'joining', asked: false })
  const attempts = useRef(0)

  useEffect(() => {
    const stop = startAnalytics()
    // A page can go at any moment; what's waiting goes with it.
    const onHide = () => void flushAnalytics({ final: true })
    window.addEventListener('pagehide', onHide)
    return () => {
      stop()
      window.removeEventListener('pagehide', onHide)
    }
  }, [])
  // Another link pasted into this tab opens that document instead, from a fresh start.
  useEffect(() => {
    const onHash = () => location.reload()
    window.addEventListener('hashchange', onHash)
    return () => window.removeEventListener('hashchange', onHash)
  }, [])
  // Closing the page is fine once everyone has what was done here, as closing a guest's tab is in
  // the app. It asks while a change hasn't reached the person sharing yet, and always once sharing
  // has stopped, when this copy is the only one.
  useEffect(() => {
    if (phase.at !== 'open') return
    const tabId = phase.tabId
    const onLeave = (e: BeforeUnloadEvent) => {
      // What's being typed in a cell counts too.
      getEditor(tabId)?.prepareSave?.()
      const status = useCollab.getState()[tabId]?.status
      if (status !== 'live' || engineOf(tabId)?.doc.collabPending()) e.preventDefault()
    }
    window.addEventListener('beforeunload', onLeave)
    return () => window.removeEventListener('beforeunload', onLeave)
  }, [phase])

  const ready = who !== null || !target
  useEffect(() => {
    if (!ready) return
    track('web_opened', { has_code: !!target, first_visit: firstVisit.current })
    // Once per page, after the onboarding if it shows.
  }, [ready])

  const start = useCallback(async () => {
    if (!who || !target) return
    const attempt = ++attempts.current
    const began = performance.now()
    setPhase({ at: 'joining', asked: false })
    const asked = onWebWaiting(() => {
      if (attempts.current === attempt) setPhase({ at: 'joining', asked: true })
    })
    try {
      await join(target, who, () => attempts.current !== attempt)
      if (attempts.current !== attempt) return
      const { activeId, tabs } = useWorkspace.getState()
      const tab = tabs.find((t) => t.id === activeId) ?? tabs[tabs.length - 1]
      if (!tab || !SHAREABLE.has(tab.kind)) throw new Error('Writan can’t open this kind of document.')
      track('web_joined', { kind: kindOf(tab.kind), wait_ms: roundMs(performance.now() - began) })
      setPhase({ at: 'open', tabId: tab.id })
    } catch (err) {
      if (attempts.current !== attempt) return
      const message = String((err as Error)?.message ?? err)
      track('web_join_failed', { reason: reasonOf(message) })
      setPhase({ at: 'failed', message })
    } finally {
      asked()
    }
  }, [who, target])

  useEffect(() => {
    if (who && target) void start()
  }, [who, target])

  useKeys(phase.at === 'open' ? phase.tabId : null)

  let body: React.ReactNode
  if (!target) body = <Landing />
  else if (who === null) body = <Onboarding onDone={setWho} />
  else if (phase.at === 'open') body = <Joined tabId={phase.tabId} />
  else if (phase.at === 'joining') {
    body = (
      <div className="web-center">
        <div className="web-card" role="status">
          <Spinner size={22} />
          <h1>{phase.asked ? 'Waiting to be let in…' : 'Joining…'}</h1>
          <p className="muted">{phase.asked ? `The person sharing sees your name, ${who}, and chooses Let in.` : 'Finding the document.'}</p>
        </div>
      </div>
    )
  } else {
    body = (
      <div className="web-center">
        <div className="web-card" role="alert">
          <Logo size={40} />
          <h1>Couldn’t join</h1>
          <p className="muted">{phase.message}</p>
          <div className="web-actions">
            <Button variant="primary" onClick={() => void start()}>
              Try again
            </Button>
            <DownloadWritan place="landing" />
          </div>
        </div>
      </div>
    )
  }
  return (
    <>
      {body}
      <Dialogs />
    </>
  )
}
