// Settings › Other computers: what this computer lets paired computers open (all folders by
// default, or chosen ones), and pairing
// with another computer by a code, a tailnet, or `writan pair` on a server (lib/remote.ts).

import './share.css'
import { Monitor, Plus, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { pickFolder, showError, tildify } from '../lib/platform'
import {
  answerPairing,
  forgetMachine,
  joinPairing,
  type Machine,
  type PairEvent,
  setComputerName,
  setSharedFolders,
  shareAllFolders,
  showPairing,
  stopPairing,
  type TailnetOffer,
  tailnetOffers,
  useRemote,
} from '../lib/remote'
import { showAddServer } from '../state/servers'
import { Button, IconButton, Modal, Segmented, SettingsRow, SettingsSection, Spinner, TextField } from './ui'

const message = (err: unknown) => String((err as Error)?.message ?? err)

export function ComputersPage() {
  const status = useRemote((s) => s.status)
  const [adding, setAdding] = useState(false)
  const [name, setName] = useState<string | null>(null)
  useEffect(() => {
    void useRemote.getState().load()
  }, [])
  if (!status) return <Spinner />
  const folders = status.folders
  const all = status.allFolders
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
  const forget = (m: Machine) => void forgetMachine(m.id).catch((err) => showError(message(err), `Couldn’t forget ${m.name}`))
  const servers = status.machines.filter((m) => m.kind === 'ssh')
  const paired = status.machines.filter((m) => m.kind !== 'ssh')
  return (
    <>
      <SettingsSection
        title="Servers"
        hint="Open and edit files on a Linux computer you reach with ssh. They stay there."
        actions={
          <Button variant="quiet" onClick={showAddServer}>
            <Plus size={14} /> Add a server
          </Button>
        }
      >
        {servers.length ? (
          servers.map((m) => (
            <SettingsRow key={m.id} label={m.name}>
              <Button variant="quiet" onClick={() => forget(m)}>
                Remove
              </Button>
            </SettingsRow>
          ))
        ) : (
          <SettingsRow label="No servers yet" hint="Add one to see its files in the sidebar." />
        )}
      </SettingsSection>
      <SettingsSection
        title="This computer"
        hint={all ? 'Computers you pair with can open every folder in your home folder, except hidden ones.' : 'Computers you pair with can open these folders.'}
        actions={
          !all && (
            <Button variant="quiet" onClick={() => void addFolder()}>
              <Plus size={14} /> Add folder…
            </Button>
          )
        }
      >
        <SettingsRow label="Name">
          <TextField
            aria-label="This computer’s name"
            value={name ?? status.name}
            onChange={(e) => setName(e.currentTarget.value)}
            onBlur={saveName}
            onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
          />
        </SettingsRow>
        <SettingsRow label="Share">
          <Segmented
            value={all ? 'all' : 'chosen'}
            options={[
              { value: 'all', label: 'All folders' },
              { value: 'chosen', label: 'Chosen folders' },
            ]}
            onChange={(v) => shareAll(v === 'all')}
          />
        </SettingsRow>
        {!all && !folders.length && <SettingsRow label="No folders yet" hint="Add one to share it." />}
        {!all && folders.map((f) => (
          <SettingsRow key={f} label={tildify(f)}>
            <IconButton label="Stop sharing this folder" size="sm" onClick={() => change(folders.filter((x) => x !== f))}>
              <X size={14} />
            </IconButton>
          </SettingsRow>
        ))}
      </SettingsSection>
      <SettingsSection
        title="Computers"
        actions={
          <Button variant="quiet" onClick={() => setAdding(true)}>
            <Plus size={14} /> Add a computer
          </Button>
        }
      >
        {paired.length ? (
          paired.map((m) => (
            <SettingsRow key={m.id} label={m.name}>
              <Button variant="quiet" onClick={() => forget(m)}>
                Forget
              </Button>
            </SettingsRow>
          ))
        ) : (
          <SettingsRow label="No computers yet" hint="Pair one to open its files here." />
        )}
      </SettingsSection>
      {adding && <AddComputer onClose={() => setAdding(false)} />}
    </>
  )
}

/** Pairing: this computer's code, someone else's code, or a computer on the tailnet. */
function AddComputer({ onClose }: { onClose: () => void }) {
  const [code, setCode] = useState<string | null>(null)
  const [asks, setAsks] = useState<{ request: string; name: string }[]>([])
  const [typed, setTyped] = useState('')
  const [offers, setOffers] = useState<TailnetOffer[]>([])
  const [busy, setBusy] = useState(false)
  const [paired, setPaired] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const closed = useRef(false)

  useEffect(() => {
    closed.current = false
    const onEvent = (e: PairEvent) => {
      if (closed.current) return
      if (e.type === 'request') setAsks((a) => [...a.filter((x) => x.request !== e.request), { request: e.request, name: e.name }])
      else if (e.type === 'paired') setPaired(e.machine.name)
      else setError(e.message)
    }
    showPairing(onEvent).then(
      (c) => !closed.current && setCode(c),
      (err) => !closed.current && setError(message(err)),
    )
    // Writans on the tailnet that show a code too: pairing with one needs no typing.
    const look = () => void tailnetOffers().then((o) => !closed.current && setOffers(o), () => {})
    look()
    const timer = window.setInterval(look, 3000)
    return () => {
      closed.current = true
      window.clearInterval(timer)
      void stopPairing().catch(() => {})
    }
  }, [])

  const answer = (request: string, allow: boolean) => {
    setAsks((a) => a.filter((x) => x.request !== request))
    void answerPairing(request, allow).catch((err) => setError(message(err)))
  }
  const join = async (by: { code: string } | { invite: string }) => {
    setBusy(true)
    setError(null)
    try {
      const machine = await joinPairing(by)
      if (!closed.current) setPaired(machine.name)
    } catch (err) {
      if (!closed.current) setError(message(err))
    } finally {
      if (!closed.current) setBusy(false)
    }
  }
  const digits = typed.replace(/\D/g, '')

  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className="dialog share-join pair-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="pair-title"
        onSubmit={(e) => {
          e.preventDefault()
          if (digits.length === 6) void join({ code: digits })
        }}
      >
        <div className="dialog-text">
          <h2 id="pair-title">{paired ? `Paired with ${paired}` : 'Add a computer'}</h2>
          {!paired && <p>Enter this code on the other computer, or its code here.</p>}
        </div>
        {!paired && (
          <div className="share-body">
            <div className="share-sec">
              <div className="share-code">
                {code ? (
                  <span className="share-code-digits" aria-label={`Code ${code.split('').join(' ')}`}>
                    {code.slice(0, 3)}
                    <span className="share-code-gap" />
                    {code.slice(3)}
                  </span>
                ) : (
                  <Spinner size={16} />
                )}
              </div>
              {code && (
                <p className="share-note">
                  On a server, run <code>writan pair {code}</code>
                </p>
              )}
            </div>
            {asks.map((a) => (
              <div key={a.request} className="share-ask">
                <Monitor size={14} />
                <span className="share-ask-name">
                  {a.name} <span className="faint">wants to pair</span>
                </span>
                <Button variant="quiet" onClick={() => answer(a.request, false)}>
                  Deny
                </Button>
                <Button variant="primary" onClick={() => answer(a.request, true)}>
                  Allow
                </Button>
              </div>
            ))}
            <div className="share-sec">
              <TextField
                label="Enter a code"
                value={typed}
                placeholder="123 456"
                autoComplete="off"
                inputMode="numeric"
                className="share-code-field"
                onChange={(e) => setTyped(e.currentTarget.value)}
              />
              {offers.map((o) => (
                <div key={o.invite} className="share-ask">
                  <Monitor size={14} />
                  <span className="share-ask-name">
                    {o.name} <span className="faint">on your tailnet</span>
                  </span>
                  <Button disabled={busy} onClick={() => void join({ invite: o.invite })}>
                    Pair
                  </Button>
                </div>
              ))}
            </div>
            {error && <p className="share-error">{error}</p>}
          </div>
        )}
        <div className="dialog-actions">
          <Button onClick={onClose}>{paired ? 'Done' : 'Cancel'}</Button>
          {!paired && (
            <button type="submit" className="btn primary" disabled={busy || digits.length !== 6}>
              {busy ? <Spinner size={14} /> : null} Pair
            </button>
          )}
        </div>
      </form>
    </Modal>
  )
}
