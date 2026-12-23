// Open from another computer: finds a document on one of the person's servers or paired computers.
// A server's home folder is mostly builds, clones and tools, so it starts with what changed lately
// and the folders that have documents (`documents_sync` in src-tauri/server). The rest is a click away.

import './share.css'
import './servers.css'
import { ChevronLeft, ChevronRight, Folder, Plus, Search } from 'lucide-react'
import { type KeyboardEvent, type ReactNode, useEffect, useMemo, useRef, useState } from 'react'
import { matchFiles, OPENABLE, relativeDir } from '../lib/folderFiles'
import { kindFromPath } from '../lib/kinds'
import { basename, type DirEntry, dirname, listDir, tildify } from '../lib/platform'
import { relativeTime } from '../lib/relativeTime'
import { isOffline, isOthersHome, type Machine, machineFolders, parseRemotePath, type RemoteDocument, remoteDocuments, useRemote } from '../lib/remote'
import { retryServer, useServers } from '../lib/servers'
import { useFolder } from '../state/folder'
import { openFrom, showAddServer, useServersOn } from '../state/servers'
import { useWorkspace } from '../state/workspace'
import { ServerTrouble } from './Servers'
import { Button, IconButton, KindIcon, Modal, PillTabs, Spinner } from './ui'

const NONE: Machine[] = []
const RECENT = 5
/** A computer that's still connecting isn't dimmed: most are there a moment later. */
const AWAY: Record<string, string | undefined> = { offline: 'Can’t be reached', signIn: 'Needs you to sign in' }

const close = () => useServersOn.setState({ from: null })

export function OpenFrom({ id }: { id: string }) {
  const machines = useRemote((s) => s.status?.machines ?? NONE)
  const states = useServers((s) => s.states)
  const asking = useServers((s) => s.questions.length > 0)
  const machine = machines.find((m) => m.id === id)
  if (!machine) return null
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape={!asking} onClose={close}>
      <div className="dialog open-from" role="dialog" aria-modal="true" aria-label="Open from another computer">
        <div className="open-from-head">
          <PillTabs label="Computer" value={id} onChange={openFrom} options={machines.map((m) => ({ value: m.id, label: m.name, away: AWAY[states[m.id]?.state ?? ''] }))} />
          <IconButton label="Add a server" onClick={showAddServer}>
            <Plus size={14} />
          </IconButton>
        </div>
        <Browse key={id} machine={machine} />
      </div>
    </Modal>
  )
}

interface Place {
  /** The folder it shows. Null for a paired computer's list of shared folders. */
  path: string | null
  entries: DirEntry[]
  /** The documents under it. Null when they couldn't be looked for. */
  documents: RemoteDocument[] | null
}

/** Reads a folder, or with no `path` where the computer starts: its only shared folder, or the list of them. */
async function look(machine: Machine, path: string | null): Promise<Place> {
  // The person asked for it, so ssh may ask for a password.
  if (machine.kind === 'ssh') await retryServer(machine.id)
  const shared = path ? [] : (await machineFolders(machine.id)).map((f): DirEntry => ({ ...f, isDir: true }))
  const at = path ?? (shared.length === 1 ? shared[0].path : null)
  const [entries, found] = await Promise.all([
    at ? listDir(at, true) : shared,
    Promise.all((at ? [at] : shared.map((f) => f.path)).map((root) => remoteDocuments(root, OPENABLE).catch(() => null))),
  ])
  // One shared folder can be inside another.
  const documents = found.some((f) => f) ? [...new Map(found.flatMap((f) => f ?? []).map((d) => [d.path, d])).values()] : null
  // A paired computer answers with links resolved, so what's in a linked folder has another path than was asked for.
  const elsewhere = at && entries.length > 0 && !isIn(entries[0].path, at.replace(/[\\/]+$/, ''))
  return { path: elsewhere ? dirname(entries[0].path) : at, entries, documents }
}

function Browse({ machine }: { machine: Machine }) {
  /** The folders gone into, from where the computer starts. */
  const [into, setInto] = useState<string[]>([])
  const [place, setPlace] = useState<Place | null>(null)
  const [failed, setFailed] = useState<{ away: boolean; why: string } | null>(null)
  const [attempt, setAttempt] = useState(0)
  const [query, setQuery] = useState('')
  const [all, setAll] = useState(false)
  const server = useServers((s) => s.states[machine.id])
  const input = useRef<HTMLInputElement>(null)
  const list = useRef<HTMLDivElement>(null)
  const folder = into.at(-1) ?? null

  useEffect(() => {
    let live = true
    setPlace(null)
    setFailed(null)
    look(machine, folder).then(
      (p) => live && setPlace(p),
      (err) => live && setFailed({ away: isOffline(err), why: String((err as Error)?.message ?? err) }),
    )
    return () => {
      live = false
    }
  }, [machine, folder, attempt])
  // It came back by itself. A folder it wouldn't open stays refused.
  const back = !!failed?.away && server?.state === 'online'
  useEffect(() => {
    if (back) setAttempt((n) => n + 1)
  }, [back])

  const go = (next: string[]) => {
    setInto(next)
    setQuery('')
    setAll(false)
    input.current?.focus()
  }
  const open = (path: string) => {
    close()
    void useWorkspace.getState().openPaths([path])
  }

  const typed = query.trim()
  const root = place?.path ?? ''
  const { recent, folders, others, files, dirs } = useMemo(() => sort(place), [place])
  // Every folder here counts, so typing its name finds a hidden one too.
  const named = typed ? dirs.filter((e) => e.name.toLowerCase().includes(typed.toLowerCase())) : []
  const matches = useMemo(() => {
    const paths = typed && place?.documents ? place.documents.map((d) => d.path) : []
    return [...new Set(basesOf(place).flatMap(({ base }) => matchFiles(paths.filter((p) => isIn(p, base)), typed, base)))]
  }, [place, typed])
  // A whole home folder isn't something to keep in the sidebar.
  const keepable = !!root && !isOthersHome(root) && !(machine.kind === 'ssh' && !folder)

  const onKeyDown = (e: KeyboardEvent) => {
    const rows = [...(list.current?.querySelectorAll<HTMLElement>('button') ?? [])]
    const at = rows.indexOf(document.activeElement as HTMLElement)
    if (e.key === 'ArrowDown') rows[at + 1]?.focus()
    else if (e.key === 'ArrowUp') (rows[at - 1] ?? input.current)?.focus()
    else if (e.key === 'Enter' && document.activeElement === input.current && typed) rows[0]?.click()
    else return
    e.preventDefault()
  }

  const file = (path: string, end?: string) => <Row key={path} icon={<KindIcon kind={kindFromPath(path)!} />} name={basename(path)} detail={detailOf(place, path)} end={end} onClick={() => open(path)} />
  const dir = (e: DirEntry) => <Row key={e.path} icon={<Folder size={14} />} name={e.name} end={<ChevronRight size={13} />} onClick={() => go([...into, e.path])} />

  let body: ReactNode
  const retry = () => setAttempt((n) => n + 1)
  if (failed?.away) body = <ServerTrouble name={machine.name} error={server?.error} onRetry={retry} />
  else if (failed) {
    body = (
      <div className="server-trouble" role="alert">
        <p>{failed.why}</p>
        <Button onClick={retry}>Retry</Button>
      </div>
    )
  }
  else if (!place) {
    body = (
      <p className="open-from-note">
        <Spinner size={13} /> {server && server.state !== 'online' ? `Connecting to ${machine.name}…` : 'Looking…'}
      </p>
    )
  } else if (typed) {
    body = matches.length || named.length ? (
      <>
        {named.map(dir)}
        {matches.map((path) => file(path))}
      </>
    ) : (
      <p className="open-from-note">No documents match “{typed}”. Folders with code or tools aren’t searched until you go into them.</p>
    )
  } else if (!place.entries.length) body = <p className="open-from-note">{root ? 'This folder is empty.' : `${machine.name} shares no folders.`}</p>
  else {
    body = (
      <>
        {!folder && recent.length > 0 && (
          <>
            <h3>Recently changed</h3>
            {recent.map((d) => file(d.path, relativeTime(d.modifiedMs)))}
            <h3>Folders</h3>
          </>
        )}
        {folders.map(dir)}
        {all && others.map(dir)}
        {files.map((e) => file(e.path))}
        {!folders.length && !others.length && !files.length && <p className="open-from-note">No documents in this folder.</p>}
        {!all && others.length > 0 && (
          <button type="button" className="open-from-more" onClick={() => setAll(true)}>
            Show all folders
          </button>
        )}
      </>
    )
  }

  return (
    <div className="open-from-browse" onKeyDown={onKeyDown}>
      <label className="field">
        <Search size={13} />
        <input ref={input} value={query} autoFocus spellCheck={false} placeholder={`Find a document ${folder ? 'in this folder' : `on ${machine.name}`}`} onChange={(e) => setQuery(e.currentTarget.value)} />
      </label>
      {folder && (
        <div className="open-from-path">
          <IconButton label="Back" size="sm" onClick={() => go(into.slice(0, -1))}>
            <ChevronLeft size={14} />
          </IconButton>
          <span title={folder}>{tildify(parseRemotePath(folder)!.path)}</span>
        </div>
      )}
      <div className="open-from-list" ref={list}>
        {body}
      </div>
      <div className="dialog-actions">
        <Button onClick={close}>Cancel</Button>
        {keepable && (
          <Button
            variant="primary"
            onClick={() => {
              close()
              useFolder.getState().open(root)
            }}
          >
            Open this folder
          </Button>
        )}
      </div>
    </div>
  )
}

/** The folders a place's documents were looked for in: itself, or each shared one with its name. A drive's `D:\` counts as `D:`. */
const basesOf = (place: Place | null) =>
  (place?.path ? [{ path: place.path, name: '' }] : (place?.entries ?? [])).map(({ path, name }) => ({ base: path.replace(/[\\/]+$/, ''), name }))
const isIn = (path: string, base: string) => path.startsWith(base) && /[\\/]/.test(path[base.length] ?? '')

/** Where in a place a document is. In a list of shared folders, that starts with the folder's name. */
function detailOf(place: Place | null, path: string) {
  const { base, name } = basesOf(place).find((b) => isIn(path, b.base)) ?? { base: '', name: '' }
  return [name, relativeDir(base, path)].filter(Boolean).join('/')
}

/** What a place shows: what changed lately, the folders with documents, the other folders, and its own documents. */
function sort(place: Place | null) {
  const documents = place?.documents ?? []
  // Programs leave most of a server's pictures.
  const recent = documents
    .filter((d) => d.modifiedMs && kindFromPath(d.path) !== 'image')
    .sort((a, b) => b.modifiedMs - a.modifiedMs)
    .slice(0, RECENT)
  const dirs = place?.entries.filter((e) => e.isDir) ?? []
  const hidden = (e: DirEntry) => e.name.startsWith('.')
  const files = place?.entries.filter((e) => !e.isDir && !hidden(e) && kindFromPath(e.name)) ?? []
  const start = (place?.path ?? '').replace(/[\\/]+$/, '').length + 1
  const having = new Set(documents.map((d) => d.path.slice(start).split(/[\\/]/, 1)[0]))
  // Someone chose the folders in a list of shared ones.
  const seen = dirs.filter((e) => !place?.path || !hidden(e))
  const picked = place?.path && place.documents ? seen.filter((e) => having.has(e.name)) : seen
  // With nothing better to show, only the hidden ones are kept back.
  const folders = picked.length || files.length ? picked : seen
  const others = dirs.filter((e) => !folders.includes(e))
  return { recent, folders, others: [...others.filter((e) => !hidden(e)), ...others.filter(hidden)], files, dirs }
}

function Row({ icon, name, detail, end, onClick }: { icon: ReactNode; name: string; detail?: string; end?: ReactNode; onClick: () => void }) {
  return (
    <button type="button" className="server-host" onClick={onClick}>
      {icon}
      <span className="open-from-name">{name}</span>
      {detail && <span className="open-from-detail">{detail}</span>}
      {end && <span className="open-from-end">{end}</span>}
    </button>
  )
}
