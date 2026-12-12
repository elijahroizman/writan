import { useEffect, useRef, useState } from 'react'
import { Folder, Laptop, Plus, Trash2 } from 'lucide-react'
import type { Computer } from 'virtual:collab-wasm'
import { displayName } from '../collab/state'
import { basename } from '../lib/platform'
import { kindFromPath } from '../lib/kinds'
import { useWorkspace } from '../state/workspace'
import { KindIcon } from '../components/ui'
import { Row, Heading } from './Controls'
import { pairingKey } from './device'
import { importFile } from './files'

export type Machine = { id: string; name: string; addr: unknown }
type Entry = { name: string; path: string; isDir: boolean }
const storage = 'mobile.computers'
function machines(): Machine[] {
  return JSON.parse(localStorage.getItem(storage) || '[]')
}
export function ComputerList({ show }: { show: (machine?: Machine) => void }) {
  return (
    <>
      <h3>Computers</h3>
      <div className="m-group">
        {machines().map((machine) => (
          <Row key={machine.id} icon={<Laptop />} onClick={() => show(machine)}>
            {machine.name}
          </Row>
        ))}
        <Row icon={<Plus />} onClick={() => show()}>
          Pair a computer
        </Row>
      </div>
    </>
  )
}

export function Computers({ initial, close }: { initial?: Machine; close: () => void }) {
  const [computer, setComputer] = useState(initial)
  const [stack, setStack] = useState<Entry[]>([])
  const [code, setCode] = useState('')
  const [busy, setBusy] = useState('')
  const [error, setError] = useState('')
  const [items, setItems] = useState<Entry[]>([])
  const active = useRef(false)
  const link = useRef<Computer | undefined>(undefined)
  const [attempt, retry] = useState(0)
  const folder = stack.at(-1)
  useEffect(() => {
    active.current = true
    return () => {
      active.current = false
    }
  }, [])
  function fail(e: unknown) {
    setBusy('')
    setError(e instanceof Error ? e.message : String(e))
  }
  async function pair() {
    setBusy('Looking up computer…')
    setError('')
    try {
      const { lookupCode, loadGuestEngine } = await import('../collab/webJoin')
      const [wasm, key, entry] = await Promise.all([loadGuestEngine(), pairingKey(), lookupCode(code)])
      if (!active.current) return
      if (JSON.parse(entry).pair !== true) throw Error('Use the code from Other computers, not a document code.')
      setBusy('Approve this phone on your computer.')
      // The desktop identifies each machine by a host ID even for a read-only client.
      const hostKey = new Uint8Array(await crypto.subtle.digest('SHA-256', new Uint8Array(key)))
      let paired: Machine | undefined
      await wasm.pairComputer(key, hostKey, entry, displayName().trim() || 'Writan on iPhone', (raw) => {
        if (!active.current) throw Error('Pairing cancelled')
        const machine: Machine = JSON.parse(raw)
        localStorage.setItem(storage, JSON.stringify([...machines().filter((m) => m.id !== machine.id), machine]))
        paired = machine
      })
      if (active.current && paired) setComputer(paired)
    } catch (e) {
      fail(e)
    }
  }

  useEffect(() => {
    if (!computer) return
    let live = true
    setBusy('Connecting…')
    setError('')
    async function connect(machine: Machine) {
      const { loadGuestEngine } = await import('../collab/webJoin')
      const wasm = await loadGuestEngine()
      const connection = await wasm.openComputer(await pairingKey(), JSON.stringify(machine.addr))
      if (!live) {
        connection.close()
        connection.free()
        return
      }
      link.current = connection
      await list(connection)
    }
    async function list(conn: Computer) {
      const data = JSON.parse(new TextDecoder().decode(await conn.request('hello', '')))
      if (!live) return
      setItems(data.folders.map((path: string) => ({ path, name: basename(path) || path, isDir: true })))
      setBusy('')
    }
    void connect(computer).catch((e) => {
      if (live) fail(e)
    })
    return () => {
      live = false
      link.current?.close()
      link.current?.free()
      link.current = undefined
    }
  }, [computer, attempt])
  const levels = useRef<Entry[][]>([])
  async function choose(item: Entry) {
    if (!link.current || busy) return
    setBusy(item.isDir ? 'Opening folder…' : 'Opening a local copy…')
    setError('')
    try {
      const data = await link.current.request(item.isDir ? 'list' : 'read', item.path)
      if (!active.current) return
      if (item.isDir) {
        const entries: Entry[] = JSON.parse(new TextDecoder().decode(data))
        const visible = entries.filter((e) => e.isDir || kindFromPath(e.name))
        levels.current.push(items)
        setStack([...stack, item])
        setItems(visible)
        setBusy('')
      } else {
        const copy = await importFile(item.name, data)
        if (active.current) {
          close()
          useWorkspace.getState().openFiles([copy])
        }
      }
    } catch (e) {
      fail(e)
    }
  }
  function back() {
    if (!folder || busy) return close()
    setStack(stack.slice(0, -1))
    setItems(levels.current.pop() || [])
    setError('')
  }
  return (
    <>
      <Heading back title={folder?.name || computer?.name || 'Pair a computer'} close={back} />
      <div className="m-scroll" key={folder?.path}>
        {!computer && !busy && (
          <form
            onSubmit={(e) => {
              e.preventDefault()
              void pair()
            }}
          >
            <section className="m-intro">
              <Laptop />
              <h2>Enter a pairing code</h2>
              <p>In Writan on your computer, open Settings → Other computers → Add a computer.</p>
            </section>
            <label className="m-digits">
              {Array.from({ length: 6 }, (_, i) => (
                <span key={i}>{code[i]}</span>
              ))}
              <input
                aria-label="Pairing code"
                value={code}
                inputMode="numeric"
                autoComplete="one-time-code"
                onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
              />
            </label>
            <button className="m-primary" disabled={code.length !== 6}>
              Pair
            </button>
          </form>
        )}
        {busy && <p role="status">{busy}</p>}
        {error && <p role="alert">{error}</p>}
        {computer && !busy && (
          <>
            {error && (
              <button
                className="m-primary"
                onClick={() => {
                  setStack([])
                  levels.current = []
                  setItems([])
                  retry(attempt + 1)
                }}
              >
                Reconnect
              </button>
            )}
            {!error && (
              <>
                <h3>{folder ? 'Files' : 'Shared folders'}</h3>
                <div className="m-group">
                  {items.map((item) => (
                    <Row
                      key={item.path}
                      icon={item.isDir ? <Folder /> : <KindIcon kind={kindFromPath(item.name)!} size={22} />}
                      onClick={() => void choose(item)}
                    >
                      {item.name}
                    </Row>
                  ))}
                </div>
                <p>
                  {!items.length
                    ? 'No supported files or folders here.'
                    : 'Opening a file saves a copy on this device. Edits stay on this device.'}
                </p>
              </>
            )}
            {!folder && (
              <button
                className="m-delete"
                onClick={() => {
                  localStorage.setItem(storage, JSON.stringify(machines().filter((m) => m.id !== computer.id)))
                  close()
                }}
              >
                <Trash2 size={18} />
                Forget on this device
              </button>
            )}
          </>
        )}
      </div>
    </>
  )
}
