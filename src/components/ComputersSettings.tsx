// Settings › Other computers: the servers and computers whose files open here (lib/servers.ts,
// lib/remote.ts), and the computers that may open this one's.

import './share.css'
import { Monitor, Plus, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { pickFolder, showError, tildify } from '../lib/platform'
import { answerPairing, type EnteredCode, forgetMachine, joinPairing, type Machine, type PairEvent, setComputerName, setSharedFolders, shareAllFolders, showPairing, useRemote } from '../lib/remote'
import { showAddServer } from '../state/servers'
import { JoinWords } from './JoinWords'
import { Button, IconButton, Modal, Segmented, SettingsRow, SettingsSection, Spinner, TextField } from './ui'

const message = (err: unknown) => String((err as Error)?.message ?? err)

export function ComputersPage() {
  const status = useRemote((s) => s.status)
  const [dialog, setDialog] = useState<'enter' | 'show' | null>(null)
  const [name, setName] = useState<string | null>(null)
  useEffect(() => {
    void useRemote.getState().load()
  }, [])
  if (!status) return <Spinner />
  const folders = status.folders
  const all = status.allFolders
  const letIn = status.letIn ?? []
  const change = (next: string[]) => void setSharedFolders(next).catch((err) => showError(message(err), 'Couldn’t change the folders'))
  const shareAll = (next: boolean) => void shareAllFolders(next).catch((err) => showError(message(err), 'Couldn’t change the folders'))
  const addFolder = async () => {
    const path = await pickFolder()
    if (path && !folders.includes(path)) change([...folders, path])
  }
  const saveName = () => {
    const next = name?.trim()
    setName(null)
    if (next && next !== status.name) void setComputerName(next).catch((err) => showError(message(err), 'Couldn’t rename this computer'))
  }
  const remove = (m: Machine) => void forgetMachine(m.id).catch((err) => showError(message(err), `Couldn’t remove ${m.name}`))
  const row = (m: Machine) => (
    <SettingsRow key={m.id} label={m.name} hint={m.bothWays ? 'You can open each other’s files. To make it one way, remove it and add it again.' : undefined}>
      <Button variant="quiet" onClick={() => remove(m)}>
        Remove
      </Button>
    </SettingsRow>
  )
  return (
    <>
      <SettingsSection
        title="Open files from"
        hint="Their files stay where they are. Adding one doesn’t let it open yours."
        actions={
          <>
            <Button variant="quiet" onClick={() => setDialog('enter')}>
              Enter a code
            </Button>
            <Button variant="quiet" onClick={showAddServer}>
              <Plus size={14} /> Add a server
            </Button>
          </>
        }
      >
        {status.machines.length ? status.machines.map(row) : <SettingsRow label="No computers yet" hint="Add a Linux server you reach with ssh, or enter a code from another computer." />}
      </SettingsSection>
      <SettingsSection
        title="Let others open this computer’s files"
        hint={all ? 'Computers you let in can open every folder in your home folder, except hidden ones.' : 'Computers you let in can open only these folders.'}
        actions={
          <Button variant="quiet" disabled={!all && !folders.length} onClick={() => setDialog('show')}>
            Show a code
          </Button>
        }
      >
        <SettingsRow label="Share">
          <Segmented
            value={all ? 'all' : 'chosen'}
            options={[
              { value: 'chosen', label: 'Chosen folders' },
              { value: 'all', label: 'All folders' },
            ]}
            onChange={(v) => shareAll(v === 'all')}
          />
        </SettingsRow>
        {!all &&
          folders.map((f) => (
            <SettingsRow key={f} label={tildify(f)}>
              <IconButton label="Stop sharing this folder" size="sm" onClick={() => change(folders.filter((x) => x !== f))}>
                <X size={14} />
              </IconButton>
            </SettingsRow>
          ))}
        {!all && (
          <SettingsRow label={folders.length ? 'Another folder' : 'No folders yet'} hint={folders.length ? undefined : 'Nothing is shared until you add one.'}>
            <Button variant="quiet" onClick={() => void addFolder()}>
              <Plus size={14} /> Add folder…
            </Button>
          </SettingsRow>
        )}
        <SettingsRow label="This computer’s name">
          <TextField
            aria-label="This computer’s name"
            value={name ?? status.name}
            onChange={(e) => setName(e.currentTarget.value)}
            onBlur={saveName}
            onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
          />
        </SettingsRow>
        {letIn.filter((m) => !m.bothWays).map(row)}
      </SettingsSection>
      {dialog === 'enter' && <EnterCode onClose={() => setDialog(null)} />}
      {dialog === 'show' && <ShowCode onClose={() => setDialog(null)} />}
    </>
  )
}

const focus = (el: HTMLElement | null) => el?.focus({ preventScroll: true })

/** Adds the computer that shows a code. */
function EnterCode({ onClose }: { onClose: () => void }) {
  const [typed, setTyped] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** What both computers show, for the person to compare. */
  const [words, setWords] = useState<string | null>(null)
  const [agreed, setAgreed] = useState(false)
  const entered = useRef<EnteredCode | null>(null)
  const closed = useRef(false)
  useEffect(() => {
    closed.current = false
    return () => {
      closed.current = true
      entered.current?.cancel()
    }
  }, [])
  const digits = typed.replace(/\D/g, '')
  const add = async () => {
    setBusy(true)
    setError(null)
    try {
      entered.current = joinPairing(digits, (w) => !closed.current && setWords(w))
      await entered.current.machine
      if (!closed.current) onClose()
    } catch (err) {
      if (!closed.current) setError(message(err))
    } finally {
      if (!closed.current) {
        setBusy(false)
        setWords(null)
        setAgreed(false)
      }
    }
  }
  if (words) {
    const agree = () => {
      setAgreed(true)
      entered.current?.agree()
    }
    return (
      <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={onClose}>
        {/* It takes the focus from the form it replaces itself, so that Enter pressed twice says neither yes nor no. */}
        <div key={agreed ? 'wait' : 'ask'} ref={focus} tabIndex={-1} className="dialog share-join pair-dialog" role="dialog" aria-modal="true" aria-labelledby="pair-title" aria-describedby="pair-words">
          <div className="dialog-text">
            <h2 id="pair-title">{agreed ? 'Waiting for the other computer…' : 'Do both computers show these words?'}</h2>
          </div>
          <div className="share-body">
            <JoinWords id="pair-words" words={words} note={agreed ? 'Click Allow on the other computer.' : 'If the other computer shows different words, click No.'} />
          </div>
          <div className="dialog-actions">
            <Button onClick={onClose}>{agreed ? 'Cancel' : 'No'}</Button>
            {!agreed && (
              <Button variant="primary" onClick={agree}>
                Yes, they match
              </Button>
            )}
          </div>
        </div>
      </Modal>
    )
  }
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog share-join pair-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="pair-title"
        onSubmit={(e) => {
          e.preventDefault()
          if (digits.length === 6 && !busy) void add()
        }}
      >
        <div className="dialog-text">
          <h2 id="pair-title">Enter a code</h2>
          <p>On the computer with the files, open Settings › Other computers and click Show a code.</p>
        </div>
        <div className="share-body">
          <TextField label="Code" value={typed} placeholder="123 456" autoFocus autoComplete="off" inputMode="numeric" className="share-code-field" onChange={(e) => setTyped(e.currentTarget.value)} />
          {busy && <p className="share-note">Looking for the other computer…</p>}
          {error && <p className="share-error">{error}</p>}
        </div>
        <div className="dialog-actions">
          <Button onClick={onClose}>Cancel</Button>
          <button type="submit" className="btn primary" disabled={busy || digits.length !== 6}>
            {busy ? <Spinner size={14} /> : null} Add
          </button>
        </div>
      </form>
    </Modal>
  )
}

/** Shows a code that lets one computer open this one's files. */
function ShowCode({ onClose }: { onClose: () => void }) {
  const [code, setCode] = useState<string | null>(null)
  const [asks, setAsks] = useState<{ request: string; name: string; words: string }[]>([])
  const dialog = useRef<HTMLDivElement>(null)
  /** The request the code went to with Allow, while the other computer's person is asked. */
  const [allowed, setAllowed] = useState<string | null>(null)
  const [added, setAdded] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let closed = false
    const onEvent = (e: PairEvent) => {
      if (closed) return
      if (e.type === 'request') setAsks((a) => [...a.filter((x) => x.request !== e.request), { request: e.request, name: e.name, words: e.words }])
      else if (e.type === 'gone') {
        setAsks((a) => a.filter((x) => x.request !== e.request))
        setAllowed((a) => (a === e.request ? null : a))
      }
      else if (e.type === 'paired') setAdded(e.machine.name)
      else setError(e.message)
    }
    const { code, stop } = showPairing(onEvent)
    code.then(
      (c) => !closed && setCode(c),
      (err) => !closed && setError(message(err)),
    )
    return () => {
      closed = true
      stop()
    }
  }, [])
  const answer = async (request: string, allow: boolean) => {
    setError(null)
    if (allow) {
      // Before the answer, which can come after the news that the request is over.
      setAllowed(request)
      // The button that had it goes away.
      focus(dialog.current)
    }
    try {
      await answerPairing(request, allow)
    } catch (err) {
      setAllowed((a) => (a === request ? null : a))
      setError(message(err))
    }
  }
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <div ref={dialog} tabIndex={-1} className="dialog share-join pair-dialog" role="dialog" aria-modal="true" aria-labelledby="show-title">
        <div className="dialog-text">
          <h2 id="show-title">{added ? `${added} can open your files` : 'Let another computer in'}</h2>
          {!added && <p>On the other computer, open Settings › Other computers, click Enter a code and type this.</p>}
        </div>
        {!added && (
          <div className="share-body">
            <div className="share-code">
              {code ? (
                <span className="share-code-digits" aria-label={`Code ${code.split('').join(' ')}`}>
                  {code.slice(0, 3)}
                  <span className="share-code-gap" />
                  {code.slice(3)}
                </span>
              ) : (
                !error && <Spinner size={16} />
              )}
            </div>
            {asks.map((a) => (
              <div key={a.request} className="share-ask" role="alertdialog" aria-label={`${a.name} wants to open your files`} aria-describedby={`words-${a.request}`}>
                <Monitor size={14} />
                <span className="share-ask-name">
                  {a.name} <span className="faint">wants to open your files</span>
                </span>
                <JoinWords id={`words-${a.request}`} words={a.words} note={allowed === a.request ? `Now click “Yes, they match” on ${a.name}.` : `Check that ${a.name} shows the same words.`} />
                {allowed !== a.request && (
                  <>
                    <Button variant="quiet" onClick={() => void answer(a.request, false)}>
                      Deny
                    </Button>
                    <Button variant="primary" disabled={!!allowed} onClick={() => void answer(a.request, true)}>
                      Allow
                    </Button>
                  </>
                )}
              </div>
            ))}
            {error && <p className="share-error">{error}</p>}
          </div>
        )}
        <div className="dialog-actions">
          <Button onClick={onClose}>{added ? 'Done' : 'Cancel'}</Button>
        </div>
      </div>
    </Modal>
  )
}
