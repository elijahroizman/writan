// Sharing a document, over the internet in the app and on the network in a browser: the title
// bar's button and panel, and the dialog for joining what someone else shared. The work is in collab/session.ts.

import { Check, ClipboardPaste, Copy, Link2, LogIn, RefreshCw, X } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { colorFor, displayName, join, newCode, setDisplayName, share, stop, useCollab, type Peer } from '../collab/session'
import { cancelJoins, parseCode, parseInvite } from '../collab/transport'
import { PeerAvatar } from '../collab/cursors'
import { askForNetwork, NETWORK_ASK, NETWORK_DENIED, openNetworkSettings, whileNetworkAllowed } from '../collab/network'
import { webLink } from '../collab/webLink'
import { isMac, isMobile, isTauri, isWeb } from '../lib/platform'
import { showJoinDialog, showSharePanel, useSharePanel } from '../state/modals'
import { useWorkspace } from '../state/workspace'
import { canShare, ShareButton } from './ShareButton'
import { Button, Modal, Spinner, TextField } from './ui'

export { canShare, ShareButton, showJoinDialog, showSharePanel, useSharePanel }

function useName() {
  const [name, setName] = useState(displayName)
  return [name, (n: string) => setName(n)] as const
}

/** What to say while macOS hasn't let Writan reach the network: waiting for an answer to its
 * question, or turned down. */
type Network = 'waiting' | 'denied' | null

function NetworkNote({ state }: { state: Network }) {
  if (!state) return null
  return (
    <div className="share-network" role="status">
      <p>{state === 'waiting' ? NETWORK_ASK : NETWORK_DENIED}</p>
      {isMac && <Button onClick={openNetworkSettings}>Open Settings</Button>}
    </div>
  )
}


const Avatar = PeerAvatar

export function SharePanel({ tabId, anchor }: { tabId: string; anchor: React.RefObject<HTMLButtonElement | null> }) {
  const state = useCollab((s) => s[tabId])
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === tabId))
  const panel = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x: 0, y: 0 })
  const [name, setName] = useName()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [copied, setCopied] = useState<'code' | 'link' | 'web' | null>(null)
  // Whether to show the browser link to copy by hand, after the clipboard refused it.
  const [webShown, setWebShown] = useState(false)
  const [renewing, setRenewing] = useState(false)
  const close = () => useSharePanel.setState({ tabId: null })
  // Others edit the file on disk with you, so it needs to be one, and what they start from is
  // what's saved.
  const unsaved = !tab?.path || !!tab?.dirty

  useLayoutEffect(() => {
    const place = () => {
      const rect = anchor.current?.getBoundingClientRect()
      const el = panel.current
      if (!rect || !el) return
      setPos({ x: Math.max(8, Math.min(rect.right - el.offsetWidth, window.innerWidth - el.offsetWidth - 8)), y: rect.bottom + 8 })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [anchor, state?.status, state?.waiting?.length])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close()
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node
      if (!panel.current?.contains(target) && !anchor.current?.contains(target)) close()
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('pointerdown', onDown, true)
    }
  }, [anchor])

  const start = async () => {
    const who = name.trim()
    if (!who) return setError('Type the name others will see.')
    setDisplayName(who)
    setBusy(true)
    setError(null)
    try {
      // On a Mac, macOS asks now whether Writan may reach the network, if it hasn't asked before.
      await askForNetwork()
      const ws = useWorkspace.getState()
      const current = ws.tabs.find((t) => t.id === tabId)
      if (current && (!current.path || current.dirty)) {
        const saved = (await ws.save(tabId)) && !useWorkspace.getState().tabs.find((t) => t.id === tabId)?.dirty
        if (!saved) return setError('Save the document to share it. Everyone edits the saved file with you.')
      }
      await share(tabId, who)
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
    } finally {
      setBusy(false)
    }
  }

  const renew = async () => {
    setRenewing(true)
    setError(null)
    try {
      await newCode(tabId)
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
    } finally {
      setRenewing(false)
    }
  }

  const copy = async (what: 'code' | 'link' | 'web') => {
    const text = what === 'code' ? state?.code : what === 'web' ? state?.code && webLink(state.code) : state?.invite
    if (!text) return
    let ok = false
    try {
      await navigator.clipboard.writeText(text)
      ok = true
    } catch {
      // No clipboard, or it said no.
    }
    if (what === 'web') setWebShown(!ok)
    setCopied(ok ? what : null)
    if (!ok) return
    window.setTimeout(() => setCopied(null), 1500)
  }

  const live = state && !state.private && (state.status === 'live' || state.status === 'connecting')
  const agentsHere = state?.private ? state.peers.map((p) => p.name) : []
  const you: Peer = state?.you ?? { client: 'you', name: displayName() || 'You', color: colorFor(displayName() || 'you') }

  let body: React.ReactNode
  if (!state || !live) {
    body = (
      <>
        <header className="share-head">
          {/* On a phone the share button sends a copy; editing with others is its own sheet. */}
          <h2 id="share-title">{state?.status === 'ended' || state?.status === 'disconnected' ? 'Not shared any more' : isMobile ? 'Edit together' : isTauri ? 'Share' : 'Share on your network'}</h2>
          <p>
            {state?.message ??
              (isMobile
                ? // On a phone, in plain words: who can join, and that the file stays yours.
                  `${tab?.path ? '' : 'Once it’s saved, '}${tab?.path ? 'People' : 'people'} you give the code to and let in can edit “${tab?.title ?? 'this document'}” with you while it’s open here. The file stays with you, and you save it as usual.`
                : `${isTauri ? 'People you give the code to and let in' : 'People on the same network'} can ${tab?.path ? 'open' : 'edit'} “${tab?.title ?? 'this document'}”${tab?.path ? ' and edit it' : ''} with you while it’s open here. ${tab?.path ? '' : 'Save it first: '}Your copy stays the file, and you save it as usual.`)}
          </p>
          {agentsHere.length > 0 && <p>{`${agentsHere.join(' and ')} ${agentsHere.length === 1 ? 'is' : 'are'} working in it from this computer.`}</p>}
        </header>
        {(!state || state.role === 'host') && (
          <div className="share-body">
            <TextField label="Your name" value={name} placeholder="How others see you" autoFocus={!isMobile} onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && void start()} />
            {error && <p className="share-error">{error}</p>}
            {!isTauri && !isMobile && <p className="share-note">In the browser, sharing goes through the relay at the address in workspace.collabRelay.</p>}
          </div>
        )}
        <footer className="share-foot">
          {/* The web build follows one document, from its link. */}
          {!isWeb && (
            <button type="button" className="share-link" onClick={() => useSharePanel.setState({ tabId: null, joining: true })}>
              <LogIn size={13} /> Join a shared document…
            </button>
          )}
          {state && !state.private ? (
            <Button onClick={() => stop(tabId)}>Close</Button>
          ) : (
            <Button variant="primary" disabled={busy} onClick={() => void start()}>
              {busy ? <Spinner size={14} /> : null} {isMobile ? (unsaved ? 'Save and Start Sharing' : 'Start Sharing') : unsaved ? 'Save and Share' : 'Share'}
            </Button>
          )}
        </footer>
      </>
    )
  } else {
    const host = state.role === 'host'
    body = (
      <>
        <header className="share-head">
          <h2 id="share-title">{host ? (state.internet ? 'Shared' : 'Shared on your network') : 'Editing a shared document'}</h2>
          <p>
            {state.status === 'connecting'
              ? 'Connecting…'
              : host
                ? state.internet
                  ? 'Give this code to the people you want to edit with, wherever they are. You let each of them in, and their AI agents.'
                  : state.code
                  ? 'Give this code to people on your network. Anyone with it can edit while this tab is open.'
                  : 'Send this link to people on your network. Anyone with it can edit while this tab is open.'
                : 'Your changes go to everyone in the document. The person sharing keeps the file.'}
          </p>
        </header>
        <div className="share-body">
          {host && state.code && (
            <div className="share-code">
              <span className="share-code-digits" aria-label={`Code ${state.code.split('').join(' ')}`}>
                {state.code.slice(0, 3)}
                <span className="share-code-gap" />
                {state.code.slice(3)}
              </span>
              <Button onClick={() => void copy('code')}>
                {copied === 'code' ? <Check size={14} /> : <Copy size={14} />} {copied === 'code' ? 'Copied' : 'Copy'}
              </Button>
            </div>
          )}
          {host && state.internet && state.code && (
            <div className="share-web">
              <span>Or send a link that opens it in a browser, with nothing to install.</span>
              <Button onClick={() => void copy('web')}>
                {copied === 'web' ? <Check size={14} /> : <Link2 size={14} />} {copied === 'web' ? 'Copied' : 'Copy link'}
              </Button>
            </div>
          )}
          {host && webShown && state.internet && state.code && (
            <div className="share-invite">
              <Link2 size={14} className="share-invite-icon" />
              <input readOnly value={webLink(state.code)} aria-label="Browser link" autoFocus={!isMobile} onFocus={(e) => e.currentTarget.select()} />
            </div>
          )}
          {host && state.internet && (
            <div className="share-code-meta">
              <span>The code and link work until you stop sharing or close the document.</span>
              <button type="button" className="share-link" disabled={renewing} onClick={() => void renew()}>
                <RefreshCw size={12} /> New code
              </button>
            </div>
          )}
          {host && state.internetError && <p className="share-note">Sharing over the internet didn’t start ({state.internetError}), so the code works on your network only.</p>}
          {error && <p className="share-error">{error}</p>}
          {/* A browser has no code: only the relay's link, for development and the browser tests. */}
          {host && !isTauri && !state.code && state.invite && (
            <div className="share-invite">
              <Link2 size={14} className="share-invite-icon" />
              <input readOnly value={state.invite} aria-label="Invite link" onFocus={(e) => e.currentTarget.select()} />
              <Button onClick={() => void copy('link')}>
                {copied === 'link' ? <Check size={14} /> : <Copy size={14} />} {copied === 'link' ? 'Copied' : 'Copy'}
              </Button>
            </div>
          )}
          <ul className="share-people" aria-label="People in this document">
            <li>
              <Avatar peer={you} you />
              <span>{you.name}</span>
              <span className="share-role">{host ? 'You · sharing' : 'You'}</span>
            </li>
            {state.peers.map((p) => (
              <li key={p.client}>
                <Avatar peer={p} />
                <span>{p.name || 'Someone'}</span>
                {(p.agent || p.host) && <span className="share-role">{p.agent ? 'AI agent' : 'Sharing'}</span>}
              </li>
            ))}
            {!state.peers.length && <li className="share-empty">No one else is here yet.</li>}
          </ul>
        </div>
        <footer className="share-foot">
          <Button variant={host || isMobile ? 'danger' : 'default'} block={isMobile} onClick={() => stop(tabId)}>
            {host ? 'Stop sharing' : 'Leave'}
          </Button>
        </footer>
      </>
    )
  }

  return createPortal(
    <div ref={panel} className="share-panel" role="dialog" aria-labelledby="share-title" style={{ left: pos.x, top: pos.y, maxHeight: `calc(100vh - ${pos.y + 8}px)` }}>
      {body}
      {/* On a phone Share is a sheet like the others, closed with the same X. */}
      {isMobile && (
        <button type="button" className="icon-btn share-close" aria-label="Close" onClick={close}>
          <X size={18} />
        </button>
      )}
    </div>,
    document.body,
  )
}

/** Asks for the code and joins. A browser joins with the link instead, as it has no codes. */
export function JoinDialog() {
  const open = useSharePanel((s) => s.joining)
  const [name, setName] = useName()
  const [code, setCode] = useState('')
  const usable = !!parseCode(code) || (!isTauri && !!parseInvite(code))
  // A phone asks for the code, as the app does, with Paste beside it for one sent in a message.
  const app = isTauri || isMobile
  const codeRow = useRef<HTMLDivElement>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [network, setNetwork] = useState<Network>(null)
  /** Goes up when the dialog closes, so an attempt from before doesn't open anything. */
  const attempts = useRef(0)
  if (!open) return null
  // Closing while joining gives up: the attempt goes stale, and if the person sharing lets this
  // copy in later, it leaves without opening anything.
  const close = () => {
    if (busy) cancelJoins()
    attempts.current++
    setBusy(false)
    setError(null)
    setNetwork(null)
    useSharePanel.setState({ joining: false })
  }
  const go = async () => {
    const who = name.trim()
    if (!who) return setError('Type the name others will see.')
    setDisplayName(who)
    setBusy(true)
    setError(null)
    // Closing the dialog (or trying again) makes this attempt stale: it opens nothing then,
    // and says nothing.
    const attempt = ++attempts.current
    const cancelled = () => attempts.current !== attempt || !useSharePanel.getState().joining
    try {
      await askForNetwork()
      const joined = await whileNetworkAllowed(
        () => join(code, who, cancelled).then(() => true),
        (on) => !cancelled() && setNetwork(on ? 'waiting' : null),
        cancelled,
      )
      if (cancelled()) return
      if (!joined) return setNetwork('denied')
      setNetwork(null)
      setCode('')
      useSharePanel.setState({ joining: false })
    } catch (err) {
      if (cancelled()) return
      setNetwork(null)
      setError(String((err as Error)?.message ?? err))
    } finally {
      if (attempts.current === attempt) setBusy(false)
    }
  }
  return (
    <Modal placement="top" dim="light" layer="picker" closeOnEscape onClose={close}>
      <form
        className="dialog share-join"
        role="dialog"
        aria-modal="true"
        aria-labelledby="join-title"
        onSubmit={(e) => {
          e.preventDefault()
          void go()
        }}
      >
        <div className="dialog-text">
          <h2 id="join-title">Join a shared document</h2>
          <p>{app ? 'Type or paste the code the person sharing sees. Over the internet, you wait here for them to let you in.' : 'Paste the link the person sharing copied. You both need to be on the same network.'}</p>
        </div>
        <div className="share-body">
          {isMobile ? (
            <div className="join-code-row" ref={codeRow}>
              <TextField
                label="Code"
                value={code}
                placeholder="123 456"
                autoComplete="off"
                spellCheck={false}
                inputMode="numeric"
                className="share-code-field"
                onChange={(e) => setCode(e.target.value)}
              />
              <button
                type="button"
                className="join-paste"
                onClick={async () => {
                  try {
                    const text = (await navigator.clipboard.readText()).trim()
                    if (text) return setCode(text)
                  } catch {
                    // No clipboard access: the field takes a paste from its own menu.
                  }
                  codeRow.current?.querySelector('input')?.focus()
                }}
              >
                <ClipboardPaste size={17} />
                Paste
              </button>
            </div>
          ) : (
            <TextField
              label={isTauri ? 'Code' : 'Code or link'}
              value={code}
              placeholder={isTauri ? '123 456' : 'ws://…'}
              autoFocus
              autoComplete="off"
              spellCheck={false}
              inputMode={isTauri ? 'numeric' : 'url'}
              className="share-code-field"
              onChange={(e) => setCode(e.target.value)}
            />
          )}
          <TextField label="Your name" value={name} placeholder="How others see you" onChange={(e) => setName(e.target.value)} />
          <NetworkNote state={network} />
          {error && <p className="share-error">{error}</p>}
        </div>
        <div className="dialog-actions">
          {/* A phone's sheet closes with its X. */}
          {!isMobile && <Button onClick={close}>Cancel</Button>}
          <button type="submit" className={`btn primary ${isMobile ? 'block' : ''}`} disabled={busy || !usable}>
            {busy ? <Spinner size={14} /> : null} {busy && network !== 'waiting' && parseCode(code) ? 'Joining…' : 'Join'}
          </button>
        </div>
        {/* On a phone Join is a sheet like the others, closed with the same X. */}
        {isMobile && (
          <button type="button" className="icon-btn share-close" aria-label="Close" onClick={close}>
            <X size={18} />
          </button>
        )}
      </form>
    </Modal>
  )
}
