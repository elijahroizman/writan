import {usePreviews,type Shot} from '../lib/previews/usePreviews'
import './home.css'
import { Folder, FolderOpen, Monitor, MoreHorizontal, Search, Users } from 'lucide-react'
import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { basename, dirname, revealInFinder, revealLabel, isTauri } from '../lib/platform'
import { relativeTime } from '../lib/relativeTime'
import { displayPath, isRemotePath, useRemote } from '../lib/remote'
import { openFrom } from '../state/servers'
import { folderName, useFolder } from '../state/folder'
import { showJoinDialog, usePalette } from '../state/modals'
import { keysFor, withKeys } from '../state/shortcuts'
import { useEnabledKinds } from '../state/latex'
import type { RecentFile } from '../state/workspace'
import { useWorkspace } from '../state/workspace'
import { loadSharedWithMe, useSharedWithMe } from '../state/sharedWithMe'
import { preloadable } from '../lib/preloadable'
import { cancelWarm, scheduleWarm, warmEditor } from './editorLoader'
import { EmptyState, IconButton, Kbd, KindIcon, KindShape, Logo, PillTabs, PopoverMenu, shapeOf } from './ui'

const SharedWithMe = preloadable(() => import('./SharedWithMe').then((m) => ({ default: m.SharedWithMe })))

/** Recent's filters: file types grouped the way people think of them. */
const RECENT_GROUPS = [
  {
    id: 'office',
    label: 'Office',
    none: 'Office files',
    kinds: ['docx', 'pptx', 'xlsx', 'csv'],
  },
  { id: 'notes', label: 'Notes', none: 'notes', kinds: ['md', 'txt'] },
  { id: 'pdf', label: 'PDF', none: 'PDFs', kinds: ['pdf'] },
  { id: 'image', label: 'Images', none: 'images', kinds: ['image'] },
  { id: 'latex', label: 'LaTeX', none: 'LaTeX files', kinds: ['latex'] },
] as const

type RecentGroup = (typeof RECENT_GROUPS)[number]['id']

/**
 * Home: the logo, one search field (it opens the command palette) with Open and Join beside it,
 * a tile for each kind of new file, and Recent as cards under the day each was opened. Files can be dropped anywhere on it.
 */
export const Home = memo(function Home() {
  const recents = useWorkspace((s) => s.recents)
  const theme = useWorkspace((s) => s.theme)
  const dropHover = useWorkspace((s) => s.dropHover)
  const { newDocument, openDialog, openPaths, removeRecent } = useWorkspace.getState()
  const [filter, setFilter] = useState<RecentGroup | 'all'>('all')
  const [menu, setMenu] = useState<{
    x: number
    y: number
    align?: 'end'
    file: Recent
    opener: HTMLElement
    fromMore?: boolean
  } | null>(null)
  const list = useRef<HTMLDivElement>(null)
  const recentHeader = useRef<HTMLDivElement>(null)
  const kinds = useEnabledKinds()
  const folders = useFolder((s) => s.recent)
  // A group shows while one of its file types opens (LaTeX only once it's turned on).
  const groups = RECENT_GROUPS.filter((g) => kinds.some((k) => (g.kinds as readonly string[]).includes(k.id)))
  const group = groups.find((g) => g.id === filter)
  const shownFilter = group ? filter : 'all'

  // Files and folders together, newest first. Under All, a folder stands for the files opened from
  // it; the other filters leave folders out and list those files.
  const shown = useMemo(() => {
    const files = recents.filter((r) => (group ? (group.kinds as readonly string[]).includes(r.kind) : !r.folder))
    const all: Recent[] = group ? files : [...files, ...folders.map((f) => ({ ...f, kind: 'folder' as const }))]
    return all.sort((a, b) => b.openedAt - a.openedAt)
  }, [recents, folders, group])
  const open = (r: Recent) => (r.kind === 'folder' ? useFolder.getState().open(r.path) : void openPaths([r.path]))
  useEffect(() => cancelWarm, [])
  const sharedWithMe = useSharedWithMe((s) => s.documents.length > 0 || !!s.error)
  useEffect(() => void loadSharedWithMe(), [])
  const computers = useRemote((s) => s.status?.machines.length ?? 0)
  const nameOf = (r: Recent) => (r.kind === 'folder' ? folderName(r.path) : basename(r.path))
  const shots = usePreviews(shown)

  return (
    <div className={`home ${dropHover ? 'drop' : ''}`}>
      <div className="home-inner">
        <h1 className="home-logo">
          <Logo size={44} variant={theme === 'light' ? 'light' : 'dark'} label="Writan" />
        </h1>

        <div className="home-search">
          <button
            type="button"
            className="home-search-field"
            onClick={() => usePalette.getState().setOpen(true)}
          >
            <Search size={15} strokeWidth={1.75} />
            <span className="home-search-text">Search files and commands</span>
            <Kbd keys={keysFor('command-palette')} />
          </button>
          <span className="home-search-end">
            <IconButton label={withKeys('Open a file or folder…', 'open')} onClick={() => void openDialog()}>
              <FolderOpen size={16} strokeWidth={1.75} />
            </IconButton>
            {computers > 0 && (
              <IconButton label="Open from another computer…" onClick={() => openFrom()}>
                <Monitor size={16} strokeWidth={1.75} />
              </IconButton>
            )}
            <IconButton label="Join a shared document…" onClick={() => showJoinDialog()}>
              <Users size={16} strokeWidth={1.75} />
            </IconButton>
          </span>
        </div>

        <div className="home-new" role="group" aria-label="New">
          {kinds
            .filter((k) => k.create)
            .map((k) => (
              <button
                key={k.id}
                type="button"
                className="home-new-btn"
                aria-label={k.create!.title}
                title={k.create!.hint}
                onPointerEnter={() => scheduleWarm(k.id, 75)}
                onPointerLeave={cancelWarm}
                onFocus={() => scheduleWarm(k.id, 75)}
                onBlur={cancelWarm}
                onPointerDown={() => warmEditor(k.id)}
                onClick={() => newDocument(k.id)}
              >
                <KindShape kind={k.id} />
                <span>{newName(k.create!.title)}</span>
              </button>
            ))}
        </div>

        {sharedWithMe && <SharedWithMe />}

        <section className="home-recents" aria-labelledby="home-recent-title">
          <div className="home-recents-header" ref={recentHeader}>
            <h2 id="home-recent-title">Recent</h2>
            {groups.length > 0 && (
              <PillTabs label="Show" value={shownFilter} onChange={setFilter} options={[{ value: 'all' as const, label: 'All' }, ...groups.map((g) => ({ value: g.id, label: g.label }))]} />
            )}
          </div>

          {shown.length === 0 ? (
            <EmptyState>{recents.length + folders.length === 0 ? 'Files and folders you open show up here.' : `No recent ${group?.none ?? 'files'}.`}</EmptyState>
          ) : (
            <div className="recent-days" ref={list}>
            {byDay(shown).map(({ day, files }) => (
            <section key={day} aria-label={day}>
            <h3>{day}</h3>
            <ul className="recent-grid">
              {files.map((r) => (
                <li
                  key={r.path}
                  className="recent-item"
                  // On the item, so the card and its More button both open the menu, and focus goes
                  // back to whichever had it.
                  onContextMenu={(e) => {
                    e.preventDefault()
                    const opener = (e.target as HTMLElement).closest('button')
                    if (opener)
                      setMenu({
                        x: e.clientX,
                        y: e.clientY,
                        file: r,
                        opener,
                        fromMore: opener.classList.contains('recent-more'),
                      })
                  }}
                  onKeyDown={(e) => {
                    // WebKit doesn't turn the menu key or ⇧F10 into a contextmenu event; Chromium does,
                    // and preventing the key stops it, so the menu opens once either way.
                    if (e.key !== 'ContextMenu' && !(e.shiftKey && e.key === 'F10')) return
                    const opener = (e.target as HTMLElement).closest('button')
                    if (!opener) return
                    e.preventDefault()
                    const rect = opener.getBoundingClientRect()
                    setMenu({
                      x: rect.left + 8,
                      y: rect.bottom + 4,
                      file: r,
                      opener,
                      fromMore: opener.classList.contains('recent-more'),
                    })
                  }}
                >
                  <button
                    type="button"
                    className="recent-card"
                    title={r.kind === 'folder' ? displayPath(r.path) : `${basename(r.path)}\n${prettyDir(r.path)}`}
                    onPointerEnter={r.kind !== 'folder' ? () => scheduleWarm(r.kind, 100) : undefined}
                    onPointerLeave={r.kind !== 'folder' ? cancelWarm : undefined}
                    onPointerDown={r.kind !== 'folder' ? () => warmEditor(r.kind) : undefined}
                    onClick={() => open(r)}
                  >
                    <span className="recent-thumb" aria-hidden>
                      <Thumb kind={r.kind} shot={shots.get(r.path)} />
                    </span>
                    <span className="recent-info">
                      <span className="recent-icon">{r.kind === 'folder' ? <Folder size={13} strokeWidth={1.75} /> : <KindIcon kind={r.kind} size={13} />}</span>
                      <span className="recent-name">{nameOf(r)}</span>
                      <span className="recent-time">{relativeTime(r.openedAt)}</span>
                    </span>
                  </button>
                  {/* A sibling of the card, not inside it, so it's a real button that Tab reaches. */}
                  <IconButton
                    label="More"
                    // The accessible name says which file. Set directly, so a file name never goes
                    // through the label's shortcut-symbol rewriting.
                    aria-label={`More for ${nameOf(r)}`}
                    className="recent-more"
                    aria-haspopup="menu"
                    aria-expanded={menu?.file.path === r.path && !!menu.fromMore}
                    onClick={(e) => {
                      const rect = e.currentTarget.getBoundingClientRect()
                      setMenu({
                        x: rect.right,
                        y: rect.bottom + 4,
                        align: 'end',
                        file: r,
                        opener: e.currentTarget,
                        fromMore: true,
                      })
                    }}
                  >
                    <MoreHorizontal size={15} />
                  </IconButton>
                </li>
              ))}
            </ul>
            </section>
            ))}
            </div>
          )}
        </section>
      </div>
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            { label: 'Open', onSelect: () => open(menu.file) },
            ...(isTauri && !isRemotePath(menu.file.path)
              ? [
                  {
                    label: revealLabel,
                    onSelect: () => void revealInFinder(menu.file.path),
                  },
                ]
              : []),
            {
              label: 'Remove from Recent',
              separatorBefore: true,
              onSelect: () => {
                const at = shown.findIndex((x) => x.path === menu.file.path)
                if (menu.file.kind === 'folder') useFolder.getState().forgetRecent(menu.file.path)
                removeRecent(menu.file.path)
                // Keep the user's place: the next card's More (or the previous one, or the filters
                // once the list is empty) takes the focus the removed card had.
                requestAnimationFrame(() => {
                  const more = list.current?.querySelectorAll<HTMLElement>('.recent-more')
                  const target = more?.[at] ?? more?.[at - 1] ?? recentHeader.current?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
                  target?.focus()
                })
              },
            },
          ]}
        />
      )}
    </div>
  )
})

/** A row in the Recent list: a file, or a folder opened in the sidebar. */
type Recent = RecentFile | { path: string; openedAt: number; kind: 'folder' }

/**
 * A card's picture: the file's preview when one was drawn while it was open, otherwise the shape
 * of what the file is (a page, a slide, a sheet, a folder) with its type's icon. Gray, like every
 * file-type icon.
 */
function Thumb({ kind, shot }: { kind: string; shot?: Shot }) {
  if (kind === 'folder')
    return (
      <span className="rt-folder">
        <Folder size={34} strokeWidth={1.25} />
      </span>
    )
  if (shot)
    return (
      <span className={`rt-paper rt-shot rt-shot-${shapeOf(kind)}`}>
        <img src={shot.url} width={shot.width} height={shot.height} alt="" loading="lazy" decoding="async" draggable={false} />
      </span>
    )
  return <KindShape kind={kind} />
}

/** Files newest first, under the day they were opened. */
function byDay(files: Recent[]) {
  const midnight = new Date().setHours(0, 0, 0, 0)
  const dayOf = (at: number) => (at >= midnight ? 'Today' : at >= new Date(midnight).setDate(new Date(midnight).getDate() - 1) ? 'Yesterday' : 'Earlier')
  return ['Today', 'Yesterday', 'Earlier'].map((day) => ({ day, files: files.filter((f) => dayOf(f.openedAt) === day) })).filter((d) => d.files.length)
}

/** “New document” on its own in the New row: “Document”. */
function newName(title: string) {
  const rest = title.replace(/^New\s+/i, '')
  return rest.charAt(0).toUpperCase() + rest.slice(1)
}

function prettyDir(path: string) {
  return displayPath(dirname(path))
}
