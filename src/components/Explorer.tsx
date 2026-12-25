import './explorer.css'
import { ChevronsDownUp, Copy, Folder, FolderOpen, Monitor, MoreHorizontal, RotateCw, Search, X } from 'lucide-react'
import { lazy, memo, Suspense, useEffect, useMemo, useRef, useState } from 'react'
import { folderFiles, matchFiles, relativeDir } from '../lib/folderFiles'
import { kindFromPath } from '../lib/kinds'
import type { DirEntry } from '../lib/platform'
import { basename, isTauri, listDir, revealInFinder, revealLabel } from '../lib/platform'
import { copyablePath, displayPath, isOffline, isRemotePath, isServerPath, machineName, parseRemotePath, useRemote } from '../lib/remote'
import { folderName, useFolder } from '../state/folder'
import { keysFor } from '../state/shortcuts'
import { useWorkspace } from '../state/workspace'
import type { Menu, Row } from './ExplorerRows'
import { Rows } from './ExplorerRows'
import { Resizer } from './Workbench'
import type { MenuEntry } from './ui'
import { IconButton, PopoverMenu } from './ui'

const ServerAway = lazy(() => import('./Servers').then((m) => ({ default: m.ServerAway })))

/** A folder's entries, read when it's first shown and again after a refresh. `null`: its server can't be reached. */
type Entries = DirEntry[] | null | 'unreadable'
const cache = new Map<string, Promise<Entries>>()
let cacheRev = -1
function entriesOf(path: string, rev: number, hidden: boolean) {
  if (rev !== cacheRev) {
    cache.clear()
    cacheRev = rev
  }
  const key = `${hidden} ${path}`
  const hit = cache.get(key)
  if (hit) return hit
  const asked: Promise<Entries> = listDir(path, hidden).catch((err) => (isOffline(err) ? null : 'unreadable'))
  cache.set(key, asked)
  return asked
}

type Read = { entries: Entries; away: boolean }

/** The rows for a folder and the open ones in it, and every folder that has to be read for them. */
function treeRows(root: string, reads: ReadonlyMap<string, Read>, expanded: readonly string[], showAll: boolean) {
  const open = new Set(expanded)
  const rows: Row[] = []
  const folders: string[] = []
  const visit = (path: string, depth: number) => {
    folders.push(path)
    const read = reads.get(path)
    if (!read) return
    const note = (text: string) => rows.push({ key: `${path}\n`, depth, note: text })
    if (read.entries === 'unreadable') return note('Couldn’t open this folder.')
    const shown = read.entries?.filter((e) => e.isDir || showAll || kindFromPath(e.name)) ?? []
    const machine = parseRemotePath(path)?.id
    if (!shown.length && depth === 0 && (read.entries || machine)) {
      return note(read.away && machine ? `Can’t reach ${machineName(machine)}.` : showAll ? 'This folder is empty.' : 'No documents in this folder.')
    }
    shown.forEach((entry, i) => {
      const isOpen = entry.isDir && open.has(entry.path)
      rows.push({ key: entry.path, depth, entry, at: i + 1, of: shown.length, open: isOpen })
      if (isOpen) visit(entry.path, depth + 1)
    })
  }
  visit(root, 0)
  return { rows, folders }
}

/** What was there before the server went away stays. Once it's back, lib/servers.ts has the tree read again. */
function useTree(root: string, showAll: boolean) {
  const rev = useFolder((s) => s.rev)
  const expanded = useFolder((s) => s.expanded)
  const [reads, setReads] = useState<ReadonlyMap<string, Read>>(() => new Map())
  const { rows, folders } = useMemo(() => treeRows(root, reads, expanded, showAll), [root, reads, expanded, showAll])
  const asked = useRef<ReadonlyMap<string, Promise<Entries>>>(new Map())
  useEffect(() => {
    const before = asked.current
    const wanted = new Map(folders.map((path) => [path, entriesOf(path, rev, showAll)]))
    asked.current = wanted
    for (const [path, asking] of wanted) {
      if (before.get(path) === asking) continue
      void asking.then((entries) => {
        if (asked.current.get(path) !== asking) return
        setReads((was) => {
          const had = was.get(path)
          if (had && had.entries === entries && !had.away) return was
          // What was in folders closed since goes.
          const kept = [...was].filter(([path]) => asked.current.has(path))
          return new Map(kept).set(path, { entries: entries ?? had?.entries ?? null, away: !entries })
        })
      })
    }
  }, [folders, rev, showAll])
  return rows
}

export function Explorer() {
  const root = useFolder((s) => s.root)
  // For the computer's name in the header.
  useRemote((s) => s.status)
  const showAll = useFolder((s) => s.showAll)
  const rev = useFolder((s) => s.rev)
  const [filter, setFilter] = useState('')
  const [menu, setMenu] = useState<Menu | null>(null)
  const [more, setMore] = useState<{ x: number; y: number; align: 'end' } | null>(null)
  const { toggleVisible, collapseAll, refresh, close, setShowAll } = useFolder.getState()

  // Files change behind our back (Finder, sync apps): look again when the window comes back,
  // throttled so rapid window switching doesn't re-stat an entire folder tree every click.
  useEffect(() => {
    let lastRefresh = Date.now()
    const onFocus = () => {
      const now = Date.now()
      if (now - lastRefresh < 15_000) return
      lastRefresh = now
      useFolder.getState().refresh()
    }
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [])

  const activePath = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId)?.path ?? null)
  const tabPathKey = useWorkspace((s) => s.tabs.map((t) => t.path ?? '').join('\n'))
  const openPaths = useMemo(() => new Set(tabPathKey ? tabPathKey.split('\n').filter(Boolean) : []), [tabPathKey])

  if (!root) return null
  const menuItems = (entry: DirEntry): MenuEntry[] => [
    ...(!entry.isDir && kindFromPath(entry.name) ? [{ label: 'Open', onSelect: () => void useWorkspace.getState().openPaths([entry.path]) }] : []),
    ...(isTauri && !isRemotePath(entry.path) ? [{ label: revealLabel, icon: <FolderOpen size={14} />, onSelect: () => void revealInFinder(entry.path) }] : []),
    { label: 'Copy path', icon: <Copy size={14} />, onSelect: () => void navigator.clipboard?.writeText(copyablePath(entry.path)) },
  ]
  const remoteRoot = isRemotePath(root)

  return (
    <aside className="pane explorer" aria-label="Folder">
      <div className="explorer-block">
        <div className="explorer-head">
          {remoteRoot ? <Monitor size={13} /> : <Folder size={13} />}
          <span className="title" title={displayPath(root)}>
            {folderName(root)}
          </span>
          <IconButton
            label="Folder options"
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              setMore({ x: r.right, y: r.bottom + 4, align: 'end' })
            }}
          >
            <MoreHorizontal size={15} />
          </IconButton>
        </div>
        <div className="explorer-filter">
          <label className="field">
            <Search size={13} />
            <input
              value={filter}
              placeholder="Find a file"
              spellCheck={false}
              onChange={(e) => setFilter(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === 'Escape') setFilter('')
              }}
            />
            {filter && (
              <button type="button" className="explorer-clear" aria-label="Clear" onClick={() => setFilter('')}>
                <X size={12} />
              </button>
            )}
          </label>
        </div>
        {isServerPath(root) && (
          <Suspense fallback={null}>
            <ServerAway id={parseRemotePath(root)!.id} />
          </Suspense>
        )}
        {filter.trim() ? (
          <Matches root={root} query={filter.trim()} rev={rev} activePath={activePath} openPaths={openPaths} onMenu={setMenu} />
        ) : (
          <Tree root={root} showAll={showAll} activePath={activePath} openPaths={openPaths} onMenu={setMenu} />
        )}
      </div>
      <Resizer side="explorer" />
      {menu && <PopoverMenu anchor={menu} onClose={() => setMenu(null)} items={menuItems(menu.entry)} />}
      {more && (
        <PopoverMenu
          anchor={more}
          onClose={() => setMore(null)}
          items={[
            { label: 'Refresh', icon: <RotateCw size={14} />, onSelect: refresh },
            { label: 'Collapse all folders', icon: <ChevronsDownUp size={14} />, onSelect: collapseAll },
            { label: showAll ? 'Show only documents' : 'Show all files', separatorBefore: true, onSelect: () => setShowAll(!showAll) },
            ...(isTauri && !remoteRoot ? [{ label: revealLabel, icon: <FolderOpen size={14} />, onSelect: () => void revealInFinder(root) }] : []),
            { label: 'Hide folder sidebar', shortcut: keysFor('toggle-explorer'), separatorBefore: true, onSelect: toggleVisible },
            { label: 'Close folder', onSelect: close },
          ]}
        />
      )}
    </aside>
  )
}

const Tree = memo(function Tree({ root, showAll, ...rest }: { root: string; showAll: boolean; activePath: string | null; openPaths: ReadonlySet<string>; onMenu(m: Menu): void }) {
  return <Rows rows={useTree(root, showAll)} still {...rest} />
})

/** Searching: every document under the folder whose name (or folder) has the letters typed. */
const Matches = memo(function Matches({
  root,
  query,
  rev,
  activePath,
  openPaths,
  onMenu,
}: {
  root: string
  query: string
  rev: number
  activePath: string | null
  openPaths: ReadonlySet<string>
  onMenu(m: Menu): void
}) {
  const [files, setFiles] = useState<string[] | null>(null)
  useEffect(() => {
    let live = true
    setFiles(null)
    void folderFiles(root, rev).then((f) => live && setFiles(f))
    return () => {
      live = false
    }
  }, [root, rev])
  const rows = useMemo((): Row[] => {
    if (!files) return [{ key: '\n', depth: 0, note: 'Looking…' }]
    const matches = matchFiles(files, query, root)
    if (!matches.length) return [{ key: '\n', depth: 0, note: `No documents match “${query}”.` }]
    return matches.map((path, i) => ({ key: path, depth: 0, entry: { name: basename(path), path, isDir: false }, at: i + 1, of: matches.length, detail: relativeDir(root, path) }))
  }, [files, query, root])
  return <Rows rows={rows} activePath={activePath} openPaths={openPaths} onMenu={onMenu} />
})
