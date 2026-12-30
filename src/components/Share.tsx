// Sharing a document, over the internet in the app and on the network in a browser: the title
// bar's button and panel, and the dialog for joining what someone else shared. The work is in collab/session.ts.

import './share.css'
import { Check, CircleStop, Copy, Link2, LogIn, LogOut, RefreshCw, UserMinus } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { Share } from '../collab/state'
import { canRemove, colorFor, join, letIn, newCode, removeGuest, share, shownName, stop, stopOnceDone, useCollab, type Peer } from '../collab/session'
import { cancelJoins, parseCode, parseInvite } from '../collab/transport'
import { PeerAvatar } from '../collab/cursors'
import { AGENTS, type AgentId } from '../collab/agents/identity'
import { askForNetwork, NETWORK_ASK, NETWORK_DENIED, openNetworkSettings, whileNetworkAllowed } from '../collab/network'
import { OtherVersion } from '../collab/version'
import { webLink } from '../collab/webLink'
import { hasOpenModal } from '../lib/editorFocus'
import { confirmDialog, isDevCopy, isMac, isTauri, isWeb, openExternal } from '../lib/platform'
import { askName, useName } from '../state/name'
import { useSharePanel } from '../state/modals'
import { openUpdatePanel } from '../state/update'
import { useWorkspace } from '../state/workspace'
import { JoinWords } from './JoinWords'
import { Button, IconButton, Modal, Spinner, TextField } from './ui'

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

/** What closing the document does to its sharing. */
const whenClosed = (unkept: Share['unkept']) => (unkept ? `${unkept === 'full' ? 'The disk is full' : 'Writan can’t keep it on this disk'}, so sharing ends when you close the document.` : 'Closing the document pauses sharing until you open it again.')

export function SharePanel({ tabId, anchor }: { tabId: string; anchor: React.RefObject<HTMLButtonElement | null> }) {
  const state = useCollab((s) => s[tabId])
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === tabId))
  const panel = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x: 0, y: 0 })
  const name = useName((s) => s.name)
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
    // Focus the Share button when shown, or the panel container in the live-sharing view,
    // unless a modal (such as the command palette) opened while this panel chunk was loading.
    if (!hasOpenModal() && panel.current && !panel.current.contains(document.activeElement)) {
      const button = panel.current.querySelector<HTMLButtonElement>('.share-foot .btn.primary')
      ;(button ?? panel.current).focus({ preventScroll: true })
    }
    // The question before removing someone is over the panel, and takes Escape and clicks itself.
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && !hasOpenModal() && close()
    const onDown = (e: PointerEvent) => {
      // The question for their name is over the panel, not outside it.
      if (useName.getState().asking || hasOpenModal()) return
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
    const who = await askName('The people you share with see it.')
    if (!who) return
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

  const remove = async (peer: Peer) => {
    if (!state) return
    // An agent joined through its person's place in the document, so that's what goes. A relay that
    // doesn't say who that is leaves only the name, which two people can have.
    const owners = [...state.peers, ...(state.away ?? [])].filter((p) => !p.agent && (peer.person ? p.client === peer.person : p.name === peer.owner))
    const person = !peer.agent ? peer : owners.length === 1 ? owners[0] : null
    const who = person ? shownName(state, person) : `the person behind ${shownName(state, peer)}`
    const sure = await confirmDialog(`${person ? `${who} stops` : 'They stop'} seeing changes at once, and so do AI agents that joined through them. They keep a copy as it is now. The code changes too, so give the new one to anyone who’s still to join.`, { title: `Remove ${who} from this document?`, okLabel: 'Remove', danger: true })
    if (!sure) return
    setError(null)
    try {
      await removeGuest(tabId, peer)
    } catch (err) {
      setError(String((err as Error)?.message ?? err))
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
  const you: Peer = state?.you ?? { client: 'you', name: name || 'You', color: colorFor(name || 'you') }

  let body: React.ReactNode
  if (!state || !live) {
    body = (
      <>
        <header className="share-head">
          <h2 id="share-title">{state?.status === 'ended' || state?.status === 'disconnected' ? 'Not shared any more' : isTauri ? 'Share' : 'Share on your network'}</h2>
          {state?.message && <p>{state.message}</p>}
          {agentsHere.length > 0 && <p>{`${agentsHere.join(' and ')} ${agentsHere.length === 1 ? 'is' : 'are'} working in it from this computer.`}</p>}
        </header>
        {(!state || state.role === 'host') && (
          <div className="share-body">
            {error && <p className="share-error">{error}</p>}
            {!isTauri && <p className="share-note">In the browser, sharing goes through the relay at the address in workspace.collabRelay.</p>}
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
              {busy ? <Spinner size={14} /> : null} {unsaved ? 'Save and Share' : 'Share'}
            </Button>
          )}
        </footer>
      </>
    )
  } else {
    const host = state.role === 'host'
    const waiting = host ? (state.waiting ?? []) : []
    const away = host ? (state.away ?? []) : []
    const removeButton = (p: Peer) =>
      host &&
      canRemove(p) && (
        <IconButton label={`Remove ${shownName(state, p)}`} onClick={() => void remove(p)}>
          <UserMinus size={14} />
        </IconButton>
      )
    body = (
      <>
        <header className="share-head">
          <h2 id="share-title">{host ? (state.internet ? 'Shared' : 'Shared on your network') : 'Editing a shared document'}</h2>
          <p>{state.status === 'connecting' ? 'Connecting…' : host ? whenClosed(state.unkept) : 'The person sharing keeps the file.'}</p>
        </header>
        <div className="share-body">
          {host && (state.code || state.invite || state.internetError) && (
            <div className="share-sec">
              {state.code && (
                <div className="share-code">
                  <span className="share-code-digits" aria-label={`Code ${state.code.split('').join(' ')}`}>
                    {state.code.slice(0, 3)}
                    <span className="share-code-gap" />
                    {state.code.slice(3)}
                  </span>
                  {(state.internet || state.internetError) && (
                    <IconButton label="New code" disabled={renewing} onClick={() => void renew()}>
                      <RefreshCw size={14} />
                    </IconButton>
                  )}
                  <IconButton label={copied === 'code' ? 'Copied' : 'Copy code'} onClick={() => void copy('code')}>
                    {copied === 'code' ? <Check size={14} /> : <Copy size={14} />}
                  </IconButton>
                </div>
              )}
              {state.internet && state.code && (
                <div className="share-invite">
                  <Link2 size={13} className="share-invite-icon" />
                  <input readOnly value={webLink(state.code)} aria-label="Browser link" autoFocus={webShown} onFocus={(e) => e.currentTarget.select()} />
                  <IconButton label={copied === 'web' ? 'Copied' : 'Copy link'} onClick={() => void copy('web')}>
                    {copied === 'web' ? <Check size={14} /> : <Copy size={14} />}
                  </IconButton>
                </div>
              )}
              {/* A browser has no code: only the relay's link, for development and the browser tests. */}
              {!isTauri && !state.code && state.invite && (
                <div className="share-invite">
                  <Link2 size={13} className="share-invite-icon" />
                  <input readOnly value={state.invite} aria-label="Invite link" onFocus={(e) => e.currentTarget.select()} />
                  <IconButton label={copied === 'link' ? 'Copied' : 'Copy invite link'} onClick={() => void copy('link')}>
                    {copied === 'link' ? <Check size={14} /> : <Copy size={14} />}
                  </IconButton>
                </div>
              )}
              {state.internetError && state.code && <p className="share-note">Sharing over the internet didn’t start ({state.internetError}), so the code works on your network only.</p>}
              {state.internetError && !state.code && (
                <>
                  <p className="share-note">Writan couldn’t get a code ({state.internetError}). People you let in before don’t need one.</p>
                  <Button disabled={renewing} onClick={() => void renew()}>
                    {renewing ? <Spinner size={14} /> : null} Get a Code
                  </Button>
                </>
              )}
            </div>
          )}
          {error && <p className="share-error">{error}</p>}
          <div className="share-sec">
            {waiting.map((r) => {
              const peer: Peer = { client: r.request, name: r.name, color: r.agent && r.agent in AGENTS ? AGENTS[r.agent as AgentId].color : colorFor(r.name), ...(r.agent ? { agent: r.agent } : {}) }
              return (
                <div key={r.request} className="share-ask">
                  <Avatar peer={peer} />
                  <span className="share-ask-name">
                    {r.name} <span className="faint">wants in</span>
                  </span>
                  {r.words && <JoinWords words={r.words} note={`Check that ${r.name} sees the same words.`} />}
                  <Button variant="quiet" onClick={() => void letIn(tabId, r.request, false)}>
                    Deny
                  </Button>
                  <Button variant="primary" onClick={() => void letIn(tabId, r.request, true)}>
                    Let in
                  </Button>
                </div>
              )
            })}
            <ul className="share-people" aria-label="People in this document">
              <li>
                <Avatar peer={you} you />
                <span>{you.name}</span>
                <span className="share-role">You</span>
              </li>
              {state.peers.map((p) => (
                <li key={p.client}>
                  <Avatar peer={p} />
                  <span>{shownName(state, p)}</span>
                  {(p.agent || p.host) && <span className="share-role">{p.agent ? 'AI agent' : 'Sharing'}</span>}
                  {removeButton(p)}
                </li>
              ))}
              {away.map((p) => (
                <li key={p.client} className="share-away">
                  <Avatar peer={p} />
                  <span>{shownName(state, p)}</span>
                  <span className="share-role">Not here now</span>
                  {removeButton(p)}
                </li>
              ))}
              {!state.peers.length && !away.length && <li className="share-empty">No one else is here yet.</li>}
            </ul>
          </div>
        </div>
        <footer className="share-foot">
          <button type="button" className="share-stop" onClick={() => void stopOnceDone(tabId)}>
            {host ? <CircleStop size={15} /> : <LogOut size={15} />}
            {host ? 'Stop sharing' : 'Leave'}
          </button>
        </footer>
      </>
    )
  }

  return createPortal(
    <div ref={panel} tabIndex={-1} className="share-panel" role="dialog" aria-labelledby="share-title" style={{ left: pos.x, top: pos.y, maxHeight: `calc(100vh - ${pos.y + 8}px)` }}>
      {body}
    </div>,
    document.body,
  )
}

/** Asks for the code and joins. A browser joins with the link instead, as it has no codes. */
export function JoinDialog() {
  const open = useSharePanel((s) => s.joining)
  const [code, setCode] = useState('')
  const usable = !!parseCode(code) || (!isTauri && !!parseInvite(code))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** Why the last try failed, when the person sharing has another version: what else to do. */
  const [other, setOther] = useState<OtherVersion | null>(null)
  const [network, setNetwork] = useState<Network>(null)
  /** The two words to compare, while the person sharing decides. */
  const [words, setWords] = useState<string | null>(null)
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
    setOther(null)
    setNetwork(null)
    setWords(null)
    useSharePanel.setState({ joining: false })
  }
  const go = async () => {
    const who = await askName('The people in the document see it.')
    if (!who) return
    setBusy(true)
    setError(null)
    setOther(null)
    // Closing the dialog (or trying again) makes this attempt stale: it opens nothing then,
    // and says nothing.
    const attempt = ++attempts.current
    let opened = false
    const cancelled = () => attempts.current !== attempt || (!opened && !useSharePanel.getState().joining)
    try {
      await askForNetwork()
      const joined = await whileNetworkAllowed(
        () =>
          join(
            code,
            who,
            cancelled,
            () => {
              opened = true
              useSharePanel.setState({ joining: false })
            },
            (words) => !cancelled() && setWords(words),
          ).then(() => true),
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
      if (err instanceof OtherVersion) setOther(err)
    } finally {
      if (attempts.current === attempt) {
        setBusy(false)
        setWords(null)
      }
    }
  }
  if (words) {
    return (
      <Modal placement="top" dim="light" layer="picker" closeOnEscape onClose={close}>
        <div className="dialog share-join" role="dialog" aria-modal="true" aria-labelledby="join-title" aria-describedby="join-words">
          <div className="dialog-text">
            <h2 id="join-title">Waiting to be let in…</h2>
          </div>
          <div className="share-body">
            <JoinWords id="join-words" words={words} note="Check that the person sharing sees the same words." />
          </div>
          <div className="dialog-actions">
            {/* The form this replaces had the focus. Moving it into the dialog also has a screen reader say the words. */}
            <Button autoFocus onClick={close}>
              Cancel
            </Button>
          </div>
        </div>
      </Modal>
    )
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
          <p>{isTauri ? 'Type the code the person sharing sees in their Share panel. You wait here for them to let you in.' : 'Paste the link the person sharing copied. You both need to be on the same network.'}</p>
        </div>
        <div className="share-body">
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
          <NetworkNote state={network} />
          {error && <p className="share-error">{error}</p>}
          {other && ((other.update && !isDevCopy) || other.web) && (
            <div className="share-other">
              {other.update && !isDevCopy && (
                <Button
                  onClick={() => {
                    close()
                    openUpdatePanel()
                  }}
                >
                  Update
                </Button>
              )}
              {other.web && <Button onClick={() => void openExternal(other.web!)}>Open in browser</Button>}
            </div>
          )}
        </div>
        <div className="dialog-actions">
          <Button onClick={close}>
            Cancel
          </Button>
          <button type="submit" className="btn primary" disabled={busy || !usable}>
            {busy ? <Spinner size={14} /> : null} {busy && network !== 'waiting' && parseCode(code) ? 'Joining…' : 'Join'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
