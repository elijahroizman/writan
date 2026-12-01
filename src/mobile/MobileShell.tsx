// The phone and tablet app's shell: a breadcrumb that opens the side tabs, the side tabs, and a
// floating pill for the document in front. The editors, panels and dialogs are the desktop's;
// mobile.css lays their panels out as sheets. See docs/internals/mobile.md.
import { Camera, ChevronRight, Folder, FolderOpen, Hash, MessageSquare, Plus, Redo2, Search, Settings, Share, Undo2, X } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState, type ReactNode } from 'react'
import { create } from 'zustand'
import { PeerAvatar } from '../collab/cursors'
import { SHAREABLE, useCollab } from '../collab/session'
import { basename, dirname } from '../lib/platform'
import { useNewFile, useSharePanel, showJoinDialog } from '../state/modals'
import { useSettings } from '../state/settings'
import { getEditor, HOME_TAB_ID, useWorkspace, type DocTab } from '../state/workspace'
import type { DocKind } from '../lib/kinds'
import { KINDS } from '../lib/kinds'
import { KindIcon, Logo } from '../components/ui'
import './mobile.css'

const MobileCamera = lazy(() => import('./MobileCamera'))
const SharePanel = lazy(() => import('../components/Share').then((m) => ({ default: m.SharePanel })))

/** Whether the side tabs are out, and whether the camera is up. */
export const useMobile = create<{ side: boolean; camera: boolean }>(() => ({ side: false, camera: false }))
const setSide = (side: boolean) => useMobile.setState({ side })
export const openCamera = () => useMobile.setState({ camera: true, side: false })

/** The folder a file is in, as the breadcrumb shows it. Android hands out content URIs, which have none. */
function folderOf(path: string | null): string | null {
  // Content URIs (Android) and files read through the system picker (browser:…) have no folder to show.
  if (!path || /^[a-z]+:/i.test(path)) return null
  const dir = basename(dirname(path))
  return dir || null
}

function KindChip({ kind }: { kind: DocKind }) {
  const color = KINDS[kind]?.color ?? 'var(--kind-txt)'
  return (
    <span className="m-kind" style={{ color, background: `color-mix(in srgb, ${color} 20%, transparent)` }}>
      <KindIcon kind={kind} size={16} />
    </span>
  )
}

export function MobileShell({ children }: { children: ReactNode }) {
  const activeId = useWorkspace((s) => s.activeId)
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId))
  const side = useMobile((s) => s.side)
  const camera = useMobile((s) => s.camera)
  const home = activeId === HOME_TAB_ID || !tab

  // Opening a document from the side tabs puts it in front and the tabs away.
  useEffect(() => setSide(false), [activeId])

  return (
    <div className="m-shell" data-side={side && !home ? '' : undefined} data-home={home ? '' : undefined}>
      <div className="m-views">{children}</div>
      {home ? (
        <MobileStart />
      ) : (
        <>
          <Breadcrumb tab={tab} />
          <Pill tab={tab} />
          {side && <div className="m-scrim" onClick={() => setSide(false)} />}
          <SideTabs open={side} />
        </>
      )}
      {camera && (
        <Suspense fallback={null}>
          <MobileCamera onClose={() => useMobile.setState({ camera: false })} />
        </Suspense>
      )}
    </div>
  )
}

function Breadcrumb({ tab }: { tab: DocTab }) {
  const side = useMobile((s) => s.side)
  const folder = folderOf(tab.path)
  return (
    <div className="m-crumbs">
      <button type="button" className="m-crumb m-glass" aria-label={side ? 'Hide tabs' : 'Show tabs'} onClick={() => setSide(!side)}>
        <span className="m-crumb-toggle" data-on={side || undefined}>
          <FolderOpen size={17} />
        </span>
        {folder && (
          <>
            <span className="m-crumb-folder">
              <Folder size={14} />
              {folder}
            </span>
            <ChevronRight size={13} className="m-crumb-sep" />
          </>
        )}
        <span className="m-crumb-title">{tab.title}</span>
      </button>
      <People tab={tab} />
    </div>
  )
}

/** Who's in the document, or a share button. Opens Share as a sheet. */
function People({ tab }: { tab: DocTab }) {
  const state = useCollab((s) => s[tab.id])
  const openFor = useSharePanel((s) => s.tabId)
  const button = useRef<HTMLButtonElement>(null)
  if (!SHAREABLE.has(tab.kind) && !state) return null
  const on = state?.status === 'live' || state?.status === 'connecting'
  const peers = on ? state.peers : []
  return (
    <>
      <button ref={button} type="button" className="m-people m-glass" aria-label="Share" onClick={() => useSharePanel.setState({ tabId: openFor === tab.id ? null : tab.id })}>
        {peers.length ? (
          <span className="m-avatars">
            {peers.slice(0, 3).map((p) => (
              <PeerAvatar key={p.client} peer={p} />
            ))}
          </span>
        ) : (
          <Share size={17} />
        )}
      </button>
      {openFor === tab.id && (
        <Suspense fallback={null}>
          <SharePanel tabId={tab.id} anchor={button} />
        </Suspense>
      )}
    </>
  )
}

function run(tabId: string, action: string) {
  getEditor(tabId)?.actions?.[action]?.()
}

/** The desktop's floating bar, for a thumb: undo and redo, the document's own tools, and the camera. */
function Pill({ tab }: { tab: DocTab }) {
  const ws = useWorkspace.getState()
  const tools: { label: string; icon: ReactNode; onClick: () => void }[] = []
  // The inspector holds the desktop's formatting; on a phone it's a sheet.
  if (tab.kind === 'docx' || tab.kind === 'pptx' || tab.kind === 'xlsx' || tab.kind === 'csv')
    tools.push({ label: 'Format', icon: <span className="m-aa">Aa</span>, onClick: () => ws.toggleRight(tab.kind, tab.id) })
  tools.push({ label: 'Pages and outline', icon: <Plus size={19} />, onClick: () => ws.toggleLeft(tab.kind, tab.id) })
  if (tab.kind === 'docx') tools.push({ label: 'Comment', icon: <MessageSquare size={18} />, onClick: () => run(tab.id, 'docx.comment') })
  else tools.push({ label: 'Find', icon: <Search size={18} />, onClick: () => getEditor(tab.id)?.find?.() })
  return (
    <div className="m-pill-wrap">
      <div className="m-pill m-glass" role="toolbar" aria-label="Document">
        <button type="button" aria-label="Undo" onClick={() => run(tab.id, 'undo')}>
          <Undo2 size={18} />
        </button>
        <button type="button" aria-label="Redo" onClick={() => run(tab.id, 'redo')}>
          <Redo2 size={18} />
        </button>
        <i className="m-sep" />
        {tools.map((t) => (
          <button key={t.label} type="button" aria-label={t.label} onClick={t.onClick}>
            {t.icon}
          </button>
        ))}
        <i className="m-sep" />
        <button type="button" aria-label="Scan" className="m-accent" onClick={openCamera}>
          <Camera size={18} />
        </button>
      </div>
    </div>
  )
}

function TabRow({ tab, active }: { tab: DocTab; active: boolean }) {
  const live = useCollab((s) => s[tab.id]?.status === 'live')
  return (
    <div className="m-tab" data-active={active || undefined}>
      <button type="button" className="m-tab-main" onClick={() => useWorkspace.getState().activate(tab.id)}>
        <KindChip kind={tab.kind} />
        <span className="m-tab-text">
          <span className="m-tab-name">{tab.title}</span>
          <span className="m-tab-sub">
            {live && <i className="m-live" />}
            {tab.dirty ? 'Edited' : (folderOf(tab.path) ?? KINDS[tab.kind]?.label)}
          </span>
        </span>
      </button>
      <button type="button" className="m-tab-close" aria-label={`Close ${tab.title}`} onClick={() => void useWorkspace.getState().closeTab(tab.id)}>
        <X size={15} />
      </button>
    </div>
  )
}

function Footer() {
  return (
    <div className="m-foot">
      <button type="button" aria-label="New" onClick={() => useNewFile.getState().setOpen(true)}>
        <Plus size={19} />
      </button>
      <button type="button" aria-label="Open" onClick={() => void useWorkspace.getState().openDialog()}>
        <Folder size={18} />
      </button>
      <button type="button" aria-label="Join" onClick={() => showJoinDialog()}>
        <Hash size={18} />
      </button>
      <button type="button" aria-label="Scan" className="m-accent" onClick={openCamera}>
        <Camera size={18} />
      </button>
      <button type="button" aria-label="Settings" onClick={() => useSettings.getState().setOpen(true)}>
        <Settings size={18} />
      </button>
    </div>
  )
}

function SideTabs({ open }: { open: boolean }) {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const recents = useWorkspace((s) => s.recents)
  const openPaths = new Set(tabs.map((t) => t.path))
  return (
    <aside className="m-side m-glass" data-open={open || undefined} aria-label="Tabs" inert={!open}>
      <div className="m-side-head">
        <button type="button" className="m-crumb-toggle" data-on aria-label="Hide tabs" onClick={() => setSide(false)}>
          <FolderOpen size={17} />
        </button>
        <span className="m-side-title">Writan</span>
      </div>
      <div className="m-side-scroll">
        <div className="m-label">
          <span>Open</span>
          <span>{tabs.length}</span>
        </div>
        {tabs.map((t) => (
          <TabRow key={t.id} tab={t} active={t.id === activeId} />
        ))}
        <RecentList recents={recents.filter((r) => !openPaths.has(r.path)).slice(0, 8)} />
      </div>
      <Footer />
    </aside>
  )
}

function RecentList({ recents }: { recents: { path: string; kind: DocKind }[] }) {
  if (!recents.length) return null
  return (
    <>
      <div className="m-label">
        <span>Recent</span>
      </div>
      {recents.map((r) => (
        <button key={r.path} type="button" className="m-file" onClick={() => void useWorkspace.getState().openPaths([r.path])}>
          <KindChip kind={r.kind} />
          <span className="m-file-name">{prettyName(r.path)}</span>
          <span className="m-file-where">{folderOf(r.path) ?? ''}</span>
        </button>
      ))}
    </>
  )
}

/** A content URI's last part is percent-encoded and may carry the provider's prefix. */
function prettyName(path: string) {
  const last = decodeURIComponent(basename(path))
  return last.replace(/^.*[:/]/, '')
}

/** Nothing open: the side tabs fill the screen, with New, Open, Join and Scan at the top. */
function MobileStart() {
  const recents = useWorkspace((s) => s.recents)
  const [busy, setBusy] = useState(false)
  const actions = [
    { label: 'New', icon: <Plus size={22} />, run: () => useNewFile.getState().setOpen(true) },
    {
      label: 'Open',
      icon: <Folder size={21} />,
      run: async () => {
        if (busy) return
        setBusy(true)
        try {
          await useWorkspace.getState().openDialog()
        } finally {
          setBusy(false)
        }
      },
    },
    { label: 'Join', icon: <Hash size={21} />, run: () => showJoinDialog() },
    { label: 'Scan', icon: <Camera size={21} />, run: openCamera, accent: true },
  ]
  return (
    <div className="m-start">
      <div className="m-start-head">
        <Logo size={34} />
        <span className="m-start-title">Writan</span>
        <button type="button" className="m-icon-btn" aria-label="Settings" onClick={() => useSettings.getState().setOpen(true)}>
          <Settings size={18} />
        </button>
      </div>
      <div className="m-actions">
        {actions.map((a) => (
          <button key={a.label} type="button" className="m-action" data-accent={a.accent || undefined} onClick={() => void a.run()}>
            {a.icon}
            <span>{a.label}</span>
          </button>
        ))}
      </div>
      <div className="m-start-scroll">
        {recents.length ? (
          <RecentList recents={recents.slice(0, 30)} />
        ) : (
          <p className="m-empty">Documents you open show up here. Open one from Files, or join one someone shares with you.</p>
        )}
      </div>
    </div>
  )
}
