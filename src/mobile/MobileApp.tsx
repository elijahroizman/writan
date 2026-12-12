import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import { App } from '@capacitor/app'
import { Capacitor } from '@capacitor/core'
import {
  Camera as CameraIcon,
  Check,
  ChevronLeft,
  Copy,
  Ellipsis,
  FileDown,
  FolderOpen,
  House,
  LayoutGrid,
  List,
  PanelsTopLeft,
  Plus,
  Search,
  Settings,
  Share as ShareIcon,
  SlidersHorizontal,
  UsersRound,
  X,
} from 'lucide-react'
import { EditorSlot } from '../components/EditorSlot'
import { Dialogs } from '../components/Dialogs'
import { KindIcon, Logo } from '../components/ui'
import { usePanels } from '../components/Workbench'
import { PRESET_THEMES, orbBackground } from '../lib/themeRuntime'
import { useAppearance } from '../state/appearance'
import { usePreviews } from '../lib/previews/usePreviews'
import { useWorkspace, getEditor, HOME_TAB_ID, type RecentFile, type DocTab } from '../state/workspace'
import { useCollab, displayName, setDisplayName } from '../collab/state'
import { KINDS, stripExtension } from '../lib/kinds'
import { basename, showError } from '../lib/platform'
import { startAutosave, flushAutosave } from '../lib/autosave'
import { available, list, receive, send } from './files'
import './mobile.css'

const Camera = lazy(() => import('./Camera').then((m) => ({ default: m.Camera })))
const PeerAvatar = lazy(() => import('../collab/cursors').then((m) => ({ default: m.PeerAvatar })))
const store = useWorkspace.getState
useWorkspace.setState({ leftOpen: {}, rightOpen: {} })
const titles = {
  create: 'New',
  settings: 'Appearance',
  tabs: 'Open documents',
  actions: 'Document',
  join: 'Join a document',
  people: 'People',
  save: 'Save a copy',
  camera: 'Camera',
}
type Sheet = keyof typeof titles
const fail = (e: unknown) => void showError(e instanceof Error ? e.message : String(e))

function Library({ open }: { open: (sheet: Sheet) => void }) {
  const recents = useWorkspace((s) => s.recents)
  const tabs = useWorkspace((s) => s.tabs)
  const [browse, browsing] = useState(false)
  const [files, setFiles] = useState<RecentFile[]>([])
  const [search, filter] = useState('')
  const [rows, layout] = useState(false)
  useEffect(() => {
    if (browse) void list().then(setFiles).catch(fail)
  }, [browse, recents])
  const shown = (browse ? files : recents).filter((f) => basename(f.path).toLowerCase().includes(search.toLowerCase()))
  const shots = usePreviews(shown)
  const pick = () => void store().openDialog().catch(fail)
  return (
    <div className="m-library">
      <header>
        <Logo size={40} variant="mark" />
        <h1>Writan</h1>
        <button className="m-circle" aria-label="Open documents" onClick={() => open('tabs')}>
          <b>{tabs.length}</b>
        </button>
        <button className="m-circle" aria-label="Appearance" onClick={() => open('settings')}>
          <Settings size={22} />
        </button>
      </header>
      <label className="m-search">
        <Search size={20} />
        <input type="search" placeholder="Search files" value={search} onChange={(e) => filter(e.target.value)} />
      </label>
      <div className="m-heading">
        <h2>{browse ? 'On this device' : 'Recent'}</h2>
        <button aria-label={rows ? 'Grid' : 'List'} onClick={() => layout(!rows)}>
          {rows ? <LayoutGrid /> : <List />}
        </button>
      </div>
      {browse && (
        <button className="m-row" onClick={pick}>
          <FolderOpen />
          Import from Files
        </button>
      )}
      {shown.length ? (
        <div className={'m-grid' + (rows ? ' m-list' : '')}>
          {shown.map((f) => {
            const shot = shots.get(f.path)
            return (
              <button key={f.path} onClick={() => void store().openPaths([f.path]).catch(fail)}>
                {!rows && <div className="m-thumb">{shot ? <img src={shot.url} alt="" /> : <KindIcon kind={f.kind} size={46} />}</div>}
                <div>
                  <span style={{ color: KINDS[f.kind].color }}>
                    <KindIcon kind={f.kind} size={18} />
                  </span>
                  <span>
                    {stripExtension(basename(f.path))}
                    <small>
                      {new Date(f.openedAt).toLocaleDateString(undefined, { month: 'short', day: 'numeric' })} ·{' '}
                      {basename(f.path).split('.').pop()?.toUpperCase()}
                    </small>
                  </span>
                </div>
              </button>
            )
          })}
        </div>
      ) : search ? (
        <p>No matching files</p>
      ) : (
        !browse && (
          <div className="m-empty">
            <div aria-hidden="true">
              {['xlsx', 'docx', 'pptx'].map((k) => (
                <span key={k} style={{ color: KINDS[k].color }}>
                  <KindIcon kind={k} size={34} />
                </span>
              ))}
            </div>
            <h2>Your first document</h2>
            <p>Open a copy from Files or start with a blank page.</p>
            <button className="m-primary" onClick={pick}>
              <FolderOpen size={21} />
              Import from Files
            </button>
            <button onClick={() => open('create')}>Create new</button>
          </div>
        )
      )}
      <div className="m-dock">
        <nav>
          <button aria-pressed={!browse} onClick={() => browsing(false)}>
            <House />
            Home
          </button>
          <button aria-pressed={browse} onClick={() => browsing(true)}>
            <FolderOpen />
            Browse
          </button>
          <button onClick={() => open('join')}>
            <UsersRound />
            Join
          </button>
        </nav>
        <button className="m-circle" aria-label="Camera" onClick={() => open('camera')}>
          <CameraIcon />
        </button>
        <button className="m-circle m-primary" aria-label="New" onClick={() => open('create')}>
          <Plus size={29} />
        </button>
      </div>
    </div>
  )
}

function Appearance() {
  const mode = useWorkspace((s) => s.themeMode)
  const theme = useWorkspace((s) => s.theme)
  const selected = useAppearance((s) => s[theme])
  return (
    <>
      <div className="m-segment">
        {(['system', 'light', 'dark'] as const).map((m) => (
          <button aria-pressed={mode === m} key={m} onClick={() => store().setThemeMode(m)}>
            {m}
          </button>
        ))}
      </div>
      <div className="m-options">
        {PRESET_THEMES.map((t) => (
          <button key={t.id} aria-pressed={selected === t.id} onClick={() => useAppearance.getState().use(t.id)}>
            <i style={{ background: orbBackground(t, theme) }}>{selected === t.id && <Check />}</i>
            {t.name}
          </button>
        ))}
      </div>
    </>
  )
}

function Join({ initial, close }: { initial: string; close: () => void }) {
  const [name, setName] = useState(displayName)
  const [code, setCode] = useState(initial)
  const [waiting, setWaiting] = useState(false)
  const [error, setError] = useState('')
  const cancelled = useRef(false)
  useEffect(() => {
    cancelled.current = false
    return () => {
      cancelled.current = true
    }
  }, [])
  async function connect() {
    setWaiting(true)
    setError('')
    try {
      const { join } = await import('../collab/session')
      setDisplayName(name)
      await join(code, name.trim(), () => cancelled.current)
      if (!cancelled.current) close()
    } catch (e) {
      setWaiting(false)
      setError(e instanceof Error ? e.message : String(e))
    }
  }
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        void connect()
      }}
    >
      <input required placeholder="Your name" value={name} maxLength={48} onChange={(e) => setName(e.target.value)} />
      <input
        required
        inputMode="numeric"
        placeholder="Six-digit code"
        value={code}
        onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
      />
      <p>{error || 'The person sharing will see your name and can let you in.'}</p>
      <button className="m-primary" disabled={waiting || !name.trim() || code.length !== 6}>
        {waiting ? 'Requesting access…' : 'Ask to join'}
      </button>
    </form>
  )
}

async function share(tab: DocTab, pdf = false) {
  const { tabToPdf, readTabBytes } = await import('../lib/convert')
  const name = tab.path ? basename(tab.path) : tab.title + '.' + KINDS[tab.kind].extensions[0]
  if (!getEditor(tab.id)) throw Error('Wait for the file to finish opening.')
  await send(pdf ? tab.title + '.pdf' : name, pdf ? await tabToPdf(tab) : await readTabBytes(tab))
}

function Save({ tab, close }: { tab: DocTab; close: () => void }) {
  const [name, setName] = useState(tab.title)
  const [busy, setBusy] = useState(false)
  const ext = KINDS[tab.kind].extensions[0]
  async function save() {
    setBusy(true)
    try {
      const path = await available(name.trim().replace(new RegExp('\\.' + ext + '$', 'i'), '') + '.' + ext)
      if (await store().save(tab.id, { to: path })) close()
    } catch (e) {
      fail(e)
    } finally {
      setBusy(false)
    }
  }
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        void save()
      }}
    >
      <input
        autoFocus
        aria-label="File name"
        required
        value={name}
        onChange={(e) => setName(e.target.value)}
        onFocus={(e) => e.target.select()}
      />
      <p>Save a new .{ext} file in Writan on this device.</p>
      <button className="m-primary" disabled={!name.trim() || busy}>
        Save
      </button>
    </form>
  )
}

export default function MobileApp() {
  const tabs = useWorkspace((s) => s.tabs)
  const id = useWorkspace((s) => s.activeId)
  const tab = tabs.find((t) => t.id === id)
  const panels = usePanels((s) => s[id])
  const session = useCollab((s) => s[id])
  const [sheet, open] = useState<Sheet>()
  const [code, setCode] = useState('')
  const close = () => {
    open(undefined)
    setCode('')
  }
  const dismissPanel = () => {
    if (panels?.leftOpen) store().toggleLeft()
    if (panels?.rightOpen) store().toggleRight()
  }
  useEffect(() => {
    const stop = startAutosave()
    const resize = () => {
      const vp = window.visualViewport
      document.documentElement.style.setProperty('--mobile-h', (vp?.height ?? innerHeight) + 'px')
      document.documentElement.style.setProperty('--mobile-y', (vp?.offsetTop ?? 0) + 'px')
    }
    resize()
    visualViewport?.addEventListener('resize', resize)
    visualViewport?.addEventListener('scroll', resize)
    const inbound = async ({ url }: { url: string }) => {
      try {
        const file = await receive(url)
        if (file) {
          open(undefined)
          store().openFiles([file])
        }
      } catch (e) {
        fail(e)
      }
    }
    const listeners = Capacitor.isNativePlatform()
      ? [App.addListener('appUrlOpen', inbound), App.addListener('pause', () => void flushAutosave())]
      : []
    let active = true
    if (listeners.length)
      void App.getLaunchUrl().then((event) => {
        if (active && event) void inbound(event)
      })
    return () => {
      active = false
      stop()
      for (const l of listeners) void l.then((handle) => handle.remove())
      visualViewport?.removeEventListener('resize', resize)
      visualViewport?.removeEventListener('scroll', resize)
    }
  }, [])
  const save = () =>
    tab?.path
      ? void store()
          .save(id)
          .then((ok) => {
            if (ok) close()
          })
      : open('save')
  return (
    <div className="app mobile">
      <div className="m-content" inert={!!sheet}>
        {tab ? (
          <header className="m-head">
            <button
              aria-label="Home"
              className="m-circle"
              onClick={() => {
                dismissPanel()
                store().activate(HOME_TAB_ID)
              }}
            >
              <ChevronLeft />
            </button>
            <button className="m-title" onClick={() => open('tabs')}>
              <span>{tab.title}</span>
              <small>{session ? session.status : tab.dirty ? 'Unsaved' : tab.path ? 'On this device' : KINDS[tab.kind].short}</small>
            </button>
            {session ? (
              <button aria-label="People" onClick={() => open('people')}>
                <UsersRound />
              </button>
            ) : (
              (!tab.path || tab.dirty) && (
                <button className="m-save" onClick={save}>
                  Save
                </button>
              )
            )}
            <button aria-label="Share a copy" onClick={() => void share(tab).catch(fail)}>
              <ShareIcon size={21} />
            </button>
            <button aria-label="More" onClick={() => open('actions')}>
              <Ellipsis />
            </button>
          </header>
        ) : (
          <Library open={open} />
        )}
        <div className="views">
          {tabs.map((t) => (
            <EditorSlot key={t.id} tab={t} active={t.id === id} />
          ))}
          {(panels?.leftOpen || panels?.rightOpen) && <button className="m-dismiss" aria-label="Dismiss panel" onClick={dismissPanel} />}
        </div>
        {tab && (panels?.left || panels?.right) && (
          <div className="m-tools">
            {panels.left && (
              <button
                aria-pressed={!!panels.leftOpen}
                onClick={() => {
                  if (panels.rightOpen) store().toggleRight()
                  store().toggleLeft()
                }}
              >
                <PanelsTopLeft size={20} />
                Navigate
              </button>
            )}
            {panels.right && (
              <button
                aria-pressed={!!panels.rightOpen}
                onClick={() => {
                  if (panels.leftOpen) store().toggleLeft()
                  store().toggleRight()
                }}
              >
                <SlidersHorizontal size={20} />
                Tools
              </button>
            )}
          </div>
        )}
      </div>
      {sheet === 'camera' ? (
        <Suspense fallback={<button onClick={close}>Cancel</button>}>
          <Camera
            close={close}
            join={(c) => {
              setCode(c)
              open('join')
            }}
          />
        </Suspense>
      ) : (
        sheet && (
          <div
            className="m-backdrop"
            onClick={(e) => {
              if (e.target === e.currentTarget) close()
            }}
          >
            <section role="dialog" aria-modal="true" aria-label={titles[sheet]} className="m-sheet">
              <header>
                <h2>{sheet === 'actions' ? tab?.title : sheet === 'save' && !tab?.path ? 'Save document' : titles[sheet]}</h2>
                <button className="m-circle" aria-label="Close" onClick={close}>
                  <X size={20} />
                </button>
              </header>
              {sheet === 'settings' && <Appearance />}
              {sheet === 'join' && <Join initial={code} close={close} />}
              {sheet === 'create' && (
                <>
                  <div className="m-options">
                    {['docx', 'xlsx', 'pptx', 'md', 'txt'].map((k) => (
                      <button
                        key={k}
                        onClick={() => {
                          close()
                          store().newDocument(k)
                        }}
                      >
                        <span style={{ color: KINDS[k].color }}>
                          <KindIcon kind={k} size={30} />
                        </span>
                        {KINDS[k].short}
                      </button>
                    ))}
                    <button onClick={() => open('camera')}>
                      <CameraIcon size={30} />
                      Camera
                    </button>
                  </div>
                  <button
                    className="m-row"
                    onClick={() => {
                      close()
                      void store().openDialog().catch(fail)
                    }}
                  >
                    <FolderOpen />
                    Import from Files
                  </button>
                </>
              )}
              {sheet === 'tabs' &&
                (!tabs.length ? (
                  <p>No open documents</p>
                ) : (
                  tabs.map((t) => (
                    <div className="m-row" key={t.id}>
                      <button
                        onClick={() => {
                          store().activate(t.id)
                          close()
                        }}
                      >
                        <KindIcon kind={t.kind} size={20} />
                        {t.title}
                        {t.dirty ? ' •' : ''}
                      </button>
                      <button aria-label={'Close ' + t.title} onClick={() => void store().closeTab(t.id)}>
                        <X size={19} />
                      </button>
                    </div>
                  ))
                ))}
              {sheet === 'save' && tab && <Save tab={tab} close={close} />}
              {sheet === 'people' && session && (
                <Suspense>
                  {session.peers.map((peer) => (
                    <div className="m-row" key={peer.client}>
                      <PeerAvatar peer={peer} />
                      {peer.name}
                    </div>
                  ))}
                  <p>{session.message || 'The host saves your edits.'}</p>
                </Suspense>
              )}
              {sheet === 'actions' && tab && (
                <>
                  {!session && (
                    <button className="m-row" onClick={() => open('save')}>
                      <Copy />
                      Save {tab.path ? 'a copy' : 'document'}
                    </button>
                  )}
                  {tab.kind !== 'pdf' && (
                    <button
                      className="m-row"
                      onClick={() => {
                        close()
                        void share(tab, true).catch(fail)
                      }}
                    >
                      <FileDown />
                      Share as PDF
                    </button>
                  )}
                  {getEditor(id)?.find && (
                    <button
                      className="m-row"
                      onClick={() => {
                        close()
                        getEditor(id)?.find?.()
                      }}
                    >
                      <Search />
                      Find
                    </button>
                  )}
                  <button className="m-row" onClick={() => open('settings')}>
                    <Settings />
                    Appearance
                  </button>
                  <button
                    className="m-row"
                    onClick={() => {
                      close()
                      void store().closeTab(id)
                    }}
                  >
                    <X />
                    {session ? 'Leave document' : 'Close document'}
                  </button>
                </>
              )}
            </section>
          </div>
        )
      )}
      <Dialogs />
    </div>
  )
}
