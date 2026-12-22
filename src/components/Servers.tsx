// Adding a server, ssh's questions, and big files on their way from one (lib/servers.ts).

import './share.css'
import './servers.css'
import { CircleAlert, Monitor } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { create } from 'zustand'
import { isNetworkRefusal, NETWORK_MAYBE } from '../collab/network'
import { basename } from '../lib/platform'
import { machineFolders, useRemote } from '../lib/remote'
import { addServer, answerQuestion, knownHosts, type Question, useServers } from '../lib/servers'
import { useFolder } from '../state/folder'
import { Button, Modal, Spinner, TextField } from './ui'

/** What ssh said, and on a Mac what may be behind it. */
const message = (err: unknown) => {
  const said = String((err as Error)?.message ?? err)
  return isNetworkRefusal(said) ? `${said}\n${NETWORK_MAYBE}` : said
}

export const useAddServer = create<{ open: boolean }>(() => ({ open: false }))
export const showAddServer = () => useAddServer.setState({ open: true })

/** Everything here that shows over the window. */
export function ServerDialogs() {
  const adding = useAddServer((s) => s.open)
  const question = useServers((s) => s.questions[0])
  return (
    <>
      {adding && <AddServer onClose={() => useAddServer.setState({ open: false })} />}
      {question && <Ask key={question.question} ask={question} />}
      <Transfers />
    </>
  )
}

function AddServer({ onClose }: { onClose: () => void }) {
  const [host, setHost] = useState('')
  const [hosts, setHosts] = useState<string[]>([])
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const closed = useRef(false)
  const added = useRemote((s) => s.status?.machines)
  useEffect(() => {
    closed.current = false
    void knownHosts().then((h) => !closed.current && setHosts(h), () => {})
    return () => {
      closed.current = true
    }
  }, [])
  const add = async (to: string) => {
    setHost(to)
    setBusy(to)
    setError(null)
    try {
      const machine = await addServer(to)
      const [home] = await machineFolders(machine.id)
      if (closed.current) return
      onClose()
      if (home) useFolder.getState().open(home.path)
    } catch (err) {
      if (!closed.current) setError(message(err))
    } finally {
      if (!closed.current) setBusy(null)
    }
  }
  const typed = host.trim()
  const names = new Set(added?.filter((m) => m.kind === 'ssh').map((m) => m.name))
  const matches = hosts.filter((h) => !names.has(h) && h.toLowerCase().includes(typed.toLowerCase()))
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog share-join server-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="server-title"
        onSubmit={(e) => {
          e.preventDefault()
          if (typed && !busy) void add(typed)
        }}
      >
        <div className="dialog-text">
          <h2 id="server-title">Add a server</h2>
          <p>Any Linux computer you can reach with ssh.</p>
        </div>
        <div className="share-body">
          <TextField label="Server" value={host} placeholder="eli@example.com" autoFocus autoComplete="off" autoCapitalize="off" disabled={!!busy} onChange={(e) => setHost(e.currentTarget.value)} />
          {!busy && matches.length > 0 && (
            <div className="server-hosts" role="group" aria-label="From your ssh settings">
              {matches.map((h) => (
                <button key={h} type="button" className="server-host" onClick={() => void add(h)}>
                  <Monitor size={14} />
                  <span>{h}</span>
                </button>
              ))}
            </div>
          )}
          {error && <p className="share-error server-error" role="alert">{error}</p>}
        </div>
        <div className="dialog-actions">
          <Button onClick={onClose}>Cancel</Button>
          <button type="submit" className="btn primary" disabled={!!busy || !typed}>
            {busy ? <Spinner size={14} /> : null} {busy ? 'Connecting…' : error ? 'Retry' : 'Add'}
          </button>
        </div>
      </form>
    </Modal>
  )
}

/** One of ssh's questions, in its own words. The answer goes to ssh and is kept nowhere. */
function Ask({ ask }: { ask: Question }) {
  const [answer, setAnswer] = useState('')
  const say = (a: string | null) => answerQuestion(ask.question, a)
  const title = { secret: `Sign in to ${ask.host}`, yesNo: `Connect to ${ask.host}?`, notice: `Sign in to ${ask.host}` }[ask.kind]
  // The buttons say this part.
  const text = ask.text.replace(/\s*Are you sure you want to continue connecting \(yes\/no[^)]*\)\?\s*$/, '').trim()
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={() => say(null)}>
      <form
        className="dialog share-join server-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="ask-title"
        onSubmit={(e) => {
          e.preventDefault()
          say(ask.kind === 'yesNo' ? 'yes' : answer)
        }}
      >
        <div className="dialog-text">
          <h2 id="ask-title">{title}</h2>
          <p className="server-words">{text}</p>
        </div>
        {ask.kind === 'secret' && (
          <div className="share-body">
            <TextField aria-label={text} type="password" value={answer} autoFocus autoComplete="off" onChange={(e) => setAnswer(e.currentTarget.value)} />
          </div>
        )}
        <div className="dialog-actions">
          <Button onClick={() => say(null)}>Cancel</Button>
          {ask.kind !== 'notice' && (
            <button type="submit" className="btn primary">
              {ask.kind === 'yesNo' ? 'Connect' : 'Sign in'}
            </button>
          )}
        </div>
      </form>
    </Modal>
  )
}

function Transfers() {
  const transfers = useServers((s) => s.transfers)
  const list = Object.entries(transfers)
  if (!list.length) return null
  return (
    <div className="server-transfers" role="status">
      {list.map(([path, { done, total }]) => (
        <div key={path} className="server-transfer">
          <span>{basename(path)}</span>
          <progress value={done} max={total} aria-label={basename(path)} />
        </div>
      ))}
    </div>
  )
}

/** Why a server's files can't be shown, with a way on. */
export function ServerTrouble({ name, error, busy, onRetry }: { name: string; error?: string | null; busy?: boolean; onRetry: () => void }) {
  return (
    <div className="server-trouble" role="alert">
      <p>
        <CircleAlert size={13} /> Can’t reach {name}.
      </p>
      {error && <p className="server-words faint">{message(error)}</p>}
      <Button disabled={busy} onClick={onRetry}>
        {busy && <Spinner size={13} />} Retry
      </Button>
    </div>
  )
}
