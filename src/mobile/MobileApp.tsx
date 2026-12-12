import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import { App } from '@capacitor/app'
import { Keyboard, KeyboardResize } from '@capacitor/keyboard'
import { Capacitor } from '@capacitor/core'
import {
  Camera as CameraIcon,
  Check,
  ChevronLeft,
  Copy,
  Ellipsis,
  FileDown,
  FolderOpen,
  FilePenLine,
  Scan,
  Folder,
  ArrowRight,
  Clock,
  FilePlus,
  Hourglass,
  Palette,
  ScanLine,
  Smartphone,
  PanelsTopLeft,
  LayoutGrid,
  List,
  ChevronDown,
  Plus,
  Search,
  Settings,
  Share as ShareIcon,
  UsersRound,
  X,
} from 'lucide-react'
import { EditorSlot } from '../components/EditorSlot'
import { Dialogs } from '../components/Dialogs'
import { KindIcon, Logo } from '../components/ui'
import { usePanels } from '../components/Workbench'
import { useSettings } from '../state/settings'
import { Heading, Row, Toggle, Capture } from './Controls'
import { useAppearance } from '../state/appearance'
const Appearance = lazy(() => import('./Appearance'))
import { usePreviews } from '../lib/previews/usePreviews'
import { useWorkspace, getEditor, HOME_TAB_ID, type RecentFile, type DocTab } from '../state/workspace'
import { useCollab, displayName, setDisplayName } from '../collab/state'
import { KINDS, stripExtension } from '../lib/kinds'
import { basename, showError } from '../lib/platform'
import { startAutosave, flushAutosave, autosaveBlocker, useAutosaveStatus } from '../lib/autosave'
import { available, list, receive, send } from './files'
import './mobile.css'

const Camera = lazy(() => import('./Camera').then((m) => ({ default: m.Camera })))
const PeerAvatar = lazy(() => import('../collab/cursors').then((m) => ({ default: m.PeerAvatar })))
const store = useWorkspace.getState
useWorkspace.setState({ leftOpen: {}, rightOpen: {} })
const titles = {
  create: 'New',
  settings: 'Settings',
  appearance: 'Appearance',
  tabs: 'Open tabs',
  actions: 'Document',
  join: 'Join a document',
  people: 'People',
  save: 'Save a copy',
  camera: 'Camera',
  welcome: 'Welcome',
  export: 'Send a copy',
  share: 'Share document',
}
type Sheet = keyof typeof titles
type Open = (sheet: Sheet) => void
const fail = (e: unknown) => void showError(e instanceof Error ? e.message : String(e))
const kinds = { docx: 'Word document', xlsx: 'Spreadsheet', pptx: 'Presentation', md: 'Markdown', txt: 'Plain text' }
const pick = () => void store().openDialog().catch(fail)
function kindIcon(kind: string) {
  return (
    <span className="m-kind" style={{ color: KINDS[kind].color }}>
      <KindIcon kind={kind} size={22} />
    </span>
  )
}
function relative(time: number) {
  const mins = Math.floor((Date.now() - time) / 60000)
  if (mins < 1) return 'Just now'
  if (mins < 60) return mins + ' min ago'
  const date = new Date(time),
    today = new Date()
  if (date.toDateString() === today.toDateString()) return date.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })
  today.setDate(today.getDate() - 1)
  if (date.toDateString() === today.toDateString()) return 'Yesterday'
  return date.toLocaleDateString(undefined, mins < 10080 ? { weekday: 'long' } : { month: 'short', day: 'numeric' })
}
function Welcome({ open, close }: { open: Open; close: () => void }) {
  return (
    <div className="m-welcome">
      <Logo size={78} variant="mark" />
      <h1>Writan</h1>
      <p>
        Open a file and get to work.
        <br />
        No account needed.
      </p>
      <div className="m-fan" aria-hidden="true">
        {['pptx', 'xlsx', 'docx'].map((k) => (
          <div key={k} className={'m-thumb m-template m-' + k}>
            <div>
              <i />
              <i />
              <i />
              <i />
              <i />
            </div>
          </div>
        ))}
      </div>
      <button className="m-primary" onClick={() => open('create')}>
        Create a document
      </button>
      <button
        className="m-primary m-quiet"
        onClick={() => {
          close()
          pick()
        }}
      >
        Open a file
      </button>
      <button onClick={() => open('join')}>Join with a code</button>
    </div>
  )
}
function Library({ open }: { open: Open }) {
  const recents = useWorkspace((s) => s.recents)
  const tabs = useWorkspace((s) => s.tabs)
  const sessions = useCollab()
  const [page, go] = useState<'Home' | 'Browse' | 'Shared' | 'Search' | 'On My iPhone'>('Home')
  const [files, setFiles] = useState<RecentFile[]>([])
  const [search, filter] = useState('')
  const [rows, layout] = useState(false)
  const home = page === 'Home',
    searching = page === 'Search',
    folder = page === 'On My iPhone'
  useEffect(() => {
    if (folder || searching) void list().then(setFiles).catch(fail)
  }, [folder, searching, recents])
  const hit = (name: string) => name.toLowerCase().includes(search.toLowerCase())
  const shown = home ? recents : folder ? files : searching ? files.filter((f) => hit(basename(f.path))) : []
  const shots = usePreviews(shown)
  const shared = tabs.filter((t) => sessions[t.id])
  function searchPage() {
    filter('')
    go('Search')
  }
  return (
    <div className="m-library">
      {home ? (
        <>
          <header className="m-brand">
            <Logo size={39} variant="mark" />
            <h1>Writan</h1>
            <button className="m-circle" aria-label="Open tabs" onClick={() => open('tabs')}>
              <b>{tabs.length}</b>
            </button>
            <button className="m-circle" aria-label="Settings" onClick={() => open('settings')}>
              <Settings />
            </button>
          </header>
          <button className="m-search" onClick={searchPage}>
            <Search size={22} />
            Search files and actions
          </button>
          <div className="m-heading">
            <h2>Recent</h2>
            <button aria-label={rows ? 'Show grid' : 'Show list'} onClick={() => layout(!rows)}>
              {rows ? <LayoutGrid /> : <List />}
            </button>
          </div>
        </>
      ) : (
        <Heading
          back
          close={() => go(folder ? 'Browse' : 'Home')}
          title={page}
          action={
            page === 'Browse' ? (
              <button aria-label="Search" className="m-circle" onClick={searchPage}>
                <Search />
              </button>
            ) : folder ? (
              <button aria-label="New" className="m-circle" onClick={() => open('create')}>
                <Plus />
              </button>
            ) : undefined
          }
        />
      )}
      <div className="m-scroll" key={page}>
        {page === 'Browse' ? (
          <>
            <h3>Locations</h3>
            <div className="m-group">
              <Row icon={<Smartphone />} onClick={() => go('On My iPhone')}>
                On My iPhone
              </Row>
              <Row icon={<FolderOpen />} onClick={pick}>
                Open in Files
              </Row>
            </div>
          </>
        ) : page === 'Shared' ? (
          <>
            <button className="m-primary" onClick={() => open('join')}>
              <UsersRound />
              Join with a code
            </button>
            <h3>Editing together</h3>
            <div className="m-group">
              {shared.map((t) => (
                <Row key={t.id} icon={kindIcon(t.kind)} detail={sessions[t.id].status} onClick={() => store().activate(t.id)}>
                  {t.title}
                </Row>
              ))}
            </div>
            {!shared.length && <p>No shared documents open</p>}
          </>
        ) : (
          <>
            {searching && (
              <>
                <label className="m-search">
                  <Search />
                  <input
                    type="search"
                    autoFocus
                    placeholder="Search files and actions"
                    value={search}
                    onChange={(e) => filter(e.target.value)}
                  />
                </label>
                <h3>Actions</h3>
                <div className="m-group">
                  {hit('New document') && (
                    <Row icon={<FilePlus />} onClick={() => open('create')}>
                      New document
                    </Row>
                  )}
                  {hit('Join with a code') && (
                    <Row icon={<UsersRound />} onClick={() => open('join')}>
                      Join with a code
                    </Row>
                  )}
                  {hit('Scan a document') && (
                    <Row icon={<CameraIcon />} onClick={() => open('camera')}>
                      Scan a document
                    </Row>
                  )}
                </div>
                <h3>Files</h3>
              </>
            )}
            {folder && <h3>Documents</h3>}
            <div className={'m-grid' + (rows || !home ? ' m-list' : '')}>
              {shown.map((f) => (
                <button key={f.path} onClick={() => void store().openPaths([f.path]).catch(fail)}>
                  <div className="m-thumb">
                    {shots.has(f.path) ? <img src={shots.get(f.path)!.url} alt="" /> : <KindIcon kind={f.kind} size={46} />}
                  </div>
                  <div>
                    {kindIcon(f.kind)}
                    <span>
                      {stripExtension(basename(f.path))}
                      <small>{relative(f.openedAt)}</small>
                    </span>
                  </div>
                </button>
              ))}
            </div>
            {!shown.length &&
              (searching ? (
                <p>No matching files</p>
              ) : (
                <button className="m-primary m-quiet" onClick={pick}>
                  Open a file
                </button>
              ))}
          </>
        )}
      </div>
      {!searching && !folder && (
        <div className="m-dock">
          <nav>
            {(
              [
                ['Home', LayoutGrid],
                ['Browse', Folder],
                ['Shared', UsersRound],
              ] as const
            ).map(([name, Icon]) => (
              <button key={name} aria-pressed={page === name} onClick={() => go(name)}>
                <Icon />
                {name}
              </button>
            ))}
          </nav>
          <button className="m-circle" aria-label="Camera" onClick={() => open('camera')}>
            <CameraIcon size={27} />
          </button>
          <button className="m-circle m-blue" aria-label="New document" onClick={() => open('create')}>
            <Plus size={32} />
          </button>
        </div>
      )}
    </div>
  )
}
function SettingsPage({ open }: { open: Open }) {
  const theme = useWorkspace((s) => s.theme)
  const autosave = useSettings((s) => s.autosave.enabled)
  const [name, setName] = useState(displayName)
  const [detect, setDetect] = useState(() => localStorage.getItem('mobile.detect') !== 'off')
  return (
    <>
      <div className="m-group">
        <Row icon={<Palette />} detail={theme === 'dark' ? 'Dark' : 'Light'} onClick={() => open('appearance')}>
          Appearance
        </Row>
        <Toggle checked={autosave} change={(enabled) => useSettings.getState().setAutosave({ enabled })}>
          <Clock />
          Autosave
        </Toggle>
      </div>
      <h3>Sharing</h3>
      <div className="m-group">
        <label className="m-row">
          <UsersRound />
          Display name
          <input
            aria-label="Display name"
            placeholder="Your name"
            value={name}
            maxLength={48}
            onChange={(e) => {
              setName(e.target.value)
              setDisplayName(e.target.value)
            }}
          />
        </label>
      </div>
      <h3>Camera</h3>
      <div className="m-group">
        <Toggle
          checked={detect}
          change={(v) => {
            localStorage.setItem('mobile.detect', v ? 'on' : 'off')
            setDetect(v)
          }}
        >
          <ScanLine />
          Detect handoff codes
        </Toggle>
      </div>
      <p>Handoff codes are detected on this device.</p>
      <div className="m-group">
        <Row icon={<ArrowRight />} onClick={() => open('welcome')}>
          Welcome to Writan
        </Row>
      </div>
    </>
  )
}
function OpenTabs({ close, open }: { close: () => void; open: Open }) {
  const tabs = useWorkspace((s) => s.tabs)
  const shots = usePreviews(
    tabs.flatMap((t) => (t.path ? [{ path: t.path, kind: t.kind, openedAt: 0 }] : [])),
    true,
  )
  return (
    <div className="m-grid m-tabs">
      {tabs.map((t) => (
        <div key={t.id}>
          <button
            onClick={() => {
              store().activate(t.id)
              close()
            }}
          >
            <div className="m-thumb">
              {t.path && shots.has(t.path) ? <img alt="" src={shots.get(t.path)!.url} /> : <KindIcon kind={t.kind} size={46} />}
            </div>
            <div>
              {kindIcon(t.kind)}
              <span>
                {t.title}
                {t.dirty ? ' •' : ''}
              </span>
            </div>
          </button>
          <button className="m-circle" aria-label={'Close ' + t.title} onClick={() => void store().closeTab(t.id)}>
            <X size={17} />
          </button>
        </div>
      ))}
      <button className="m-add" onClick={() => open('create')}>
        <Plus />
        New tab
      </button>
    </div>
  )
}
function Join({ initial, close, open }: { open: Open; initial: string; close: () => void }) {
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
  if (waiting)
    return (
      <div className="m-intro m-wait">
        <Hourglass />
        <h2>Waiting for approval</h2>
        <p>The document will open as soon as the host lets you in.</p>
        <button onClick={close}>Cancel request</button>
      </div>
    )
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        void connect()
      }}
    >
      <section className="m-intro">
        <UsersRound />
        <h2>Enter a code</h2>
        <p>Ask the person sharing the document for their six-digit code.</p>
      </section>
      <div className="m-group">
        <label className="m-row">
          Your name
          <input required aria-label="Your name" value={name} maxLength={48} onChange={(e) => setName(e.target.value)} />
        </label>
      </div>
      <label className="m-digits">
        {Array.from({ length: 6 }, (_, i) => (
          <span key={i}>{code[i]}</span>
        ))}
        <input
          aria-label="Six-digit code"
          required
          inputMode="numeric"
          autoComplete="one-time-code"
          value={code}
          onChange={(e) => setCode(e.target.value.replace(/\D/g, '').slice(0, 6))}
        />
      </label>
      {error && <p role="alert">{error}</p>}
      <button className="m-primary" disabled={!name.trim() || code.length !== 6}>
        Ask to join
      </button>
      <button className="m-primary m-quiet" type="button" onClick={() => open('camera')}>
        <ScanLine />
        Scan a screen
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
  const [sheet, open] = useState<Sheet | undefined>(() =>
    !store().recents.length && !localStorage.getItem('mobile.welcome') ? 'welcome' : undefined,
  )
  const [focus, setFocus] = useState(false)
  const saveStatus = useAutosaveStatus((s) => s[id])
  const [typing, setTyping] = useState(false)
  const mode = useWorkspace((s) => s.theme)
  const defaultTheme = useAppearance((s) => s[mode] === 'workspace')
  const insert = useRef<((file: File) => Promise<void>) | undefined>(undefined)
  const [pdf, setPdf] = useState(false)
  const page = sheet === 'settings' || sheet === 'appearance' || sheet === 'tabs' || sheet === 'join' || sheet === 'welcome'
  useEffect(() => {
    if (sheet === 'welcome') localStorage.setItem('mobile.welcome', 'seen')
  }, [sheet])
  useEffect(() => {
    if (sheet !== 'camera') insert.current = undefined
  }, [sheet])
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
    const root = document.documentElement
    const native = Capacitor.isNativePlatform()
    const ios = Capacitor.getPlatform() === 'ios'
    let overlap = 0
    const showKeyboard = ({ keyboardHeight }: { keyboardHeight: number }) => {
      overlap = ios ? keyboardHeight : 0
      root.toggleAttribute('data-software-keyboard', keyboardHeight > 0)
      resize()
    }
    const hideKeyboard = () => {
      overlap = 0
      root.removeAttribute('data-software-keyboard')
      resize()
    }
    if (ios) {
      void Keyboard.setResizeMode({ mode: KeyboardResize.None })
      void Keyboard.setAccessoryBarVisible({ isVisible: false })
    }
    const resize = () => {
      const vp = window.visualViewport
      if (!native) root.toggleAttribute('data-software-keyboard', !!vp && innerHeight - vp.height > 110)
      document.documentElement.style.setProperty('--mobile-h', Math.min(vp?.height ?? innerHeight, innerHeight - overlap) + 'px')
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
      ? [
          Keyboard.addListener('keyboardWillShow', showKeyboard),
          Keyboard.addListener('keyboardDidShow', showKeyboard),
          Keyboard.addListener('keyboardWillHide', hideKeyboard),
          App.addListener('appUrlOpen', inbound),
          App.addListener('pause', () => void flushAutosave()),
        ]
      : []
    let active = true
    if (listeners.length)
      void App.getLaunchUrl().then((event) => {
        if (active && event) void inbound(event)
      })
    return () => {
      active = false
      stop()
      hideKeyboard()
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
    <div
      className="app mobile"
      data-default={defaultTheme}
      data-focus={focus || undefined}
      onFocus={(e) => {
        if (e.target.matches('.wp-input,.formula-input')) setTyping(true)
      }}
      onBlur={() => setTyping(false)}
    >
      {focus && (
        <button className="m-exit-focus" aria-label="Leave focus" onClick={() => setFocus(false)}>
          <X />
        </button>
      )}
      <div
        className="m-content"
        inert={!!sheet}
        onClickCapture={
          focus
            ? (e) => {
                e.stopPropagation()
                setFocus(false)
              }
            : undefined
        }
      >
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
            <button className="m-title" onClick={() => open('actions')}>
              <span>{tab.title}</span>
              <ChevronDown size={16} />
              {session && <small>{session.status}</small>}
            </button>
            {typing ? (
              <button
                className="m-circle m-blue"
                aria-label="Done"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => (document.activeElement as HTMLElement)?.blur()}
              >
                <Check />
              </button>
            ) : (
              <>
                {!session && (!tab.path || (tab.dirty && (autosaveBlocker(tab) || saveStatus?.state === 'error'))) && (
                  <button className="m-save" onClick={save}>
                    Save
                  </button>
                )}
                <div className="m-more">
                  {['docx', 'xlsx', 'pptx'].includes(tab.kind) ? (
                    <button aria-label={session ? 'People' : 'Share'} onClick={() => open(session ? 'people' : 'share')}>
                      <UsersRound />
                    </button>
                  ) : (
                    <button aria-label="Share a copy" onClick={() => void share(tab).catch(fail)}>
                      <ShareIcon />
                    </button>
                  )}
                  <button aria-label="More" onClick={() => open('actions')}>
                    <Ellipsis />
                  </button>
                </div>
              </>
            )}
          </header>
        ) : (
          <Library open={open} />
        )}
        <Capture.Provider
          value={(fn) => {
            insert.current = fn
            open('camera')
          }}
        >
          <div className="views">
            {tabs.map((t) => (
              <EditorSlot key={t.id} tab={t} active={t.id === id} />
            ))}
            {(panels?.leftOpen || panels?.rightOpen) && <button className="m-dismiss" aria-label="Dismiss panel" onClick={dismissPanel} />}
          </div>
        </Capture.Provider>
      </div>
      {sheet === 'camera' ? (
        <Suspense fallback={<button onClick={close}>Cancel</button>}>
          <Camera
            insert={insert.current}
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
            <section role="dialog" aria-modal="true" aria-label={titles[sheet]} className={'m-sheet' + (page ? ' m-page' : '')}>
              {sheet === 'appearance' ? (
                <Suspense>
                  <Appearance back={() => open('settings')} />
                </Suspense>
              ) : sheet === 'welcome' ? (
                <Welcome open={open} close={close} />
              ) : (
                <>
                  <Heading
                    back={page}
                    title={sheet === 'actions' ? tab!.title : sheet === 'save' && !tab?.path ? 'Save document' : titles[sheet]}
                    close={close}
                    action={
                      sheet === 'tabs' ? (
                        <button className="m-circle" aria-label="New tab" onClick={() => open('create')}>
                          <Plus />
                        </button>
                      ) : undefined
                    }
                  />
                  <div className="m-scroll" key={sheet}>
                    {sheet === 'settings' && <SettingsPage open={open} />}
                    {sheet === 'join' && <Join initial={code} close={close} open={open} />}
                    {sheet === 'create' && (
                      <>
                        <div className="m-group">
                          {Object.entries(kinds).map(([kind, label]) => (
                            <Row
                              key={kind}
                              icon={kindIcon(kind)}
                              onClick={() => {
                                close()
                                store().newDocument(kind)
                              }}
                            >
                              {label}
                            </Row>
                          ))}
                        </div>
                        <div className="m-group">
                          <Row icon={<ScanLine />} onClick={() => open('camera')}>
                            Scan to PDF
                          </Row>
                          <Row icon={<CameraIcon />} onClick={() => open('camera')}>
                            Take a photo
                          </Row>
                          <Row
                            icon={<FolderOpen />}
                            onClick={() => {
                              close()
                              pick()
                            }}
                          >
                            Open from Files
                          </Row>
                        </div>
                        <div className="m-group">
                          <Row icon={<UsersRound />} onClick={() => open('join')}>
                            Join with a code
                          </Row>
                        </div>
                      </>
                    )}
                    {sheet === 'tabs' && <OpenTabs close={close} open={open} />}
                    {sheet === 'share' && tab && (
                      <>
                        <div className="m-hero">
                          {kindIcon(tab.kind)}
                          <b>{tab.title}</b>
                        </div>
                        <div className="m-group">
                          <Row icon={<UsersRound />} onClick={() => open('join')}>
                            Join with a code
                          </Row>
                          <Row
                            icon={<ShareIcon />}
                            detail="Original file or PDF"
                            onClick={() => {
                              setPdf(false)
                              open('export')
                            }}
                          >
                            Send a copy
                          </Row>
                        </div>
                      </>
                    )}
                    {sheet === 'export' && tab && (
                      <>
                        <h3>Format</h3>
                        <div className="m-group">
                          {[false, true].map((isPDF) => (
                            <button key={String(isPDF)} className="m-row" onClick={() => setPdf(isPDF)}>
                              <span>
                                {isPDF ? 'PDF' : KINDS[tab.kind].extensions[0].toUpperCase()}
                                <small>{isPDF ? 'Fixed layout' : 'Original format'}</small>
                              </span>
                              {pdf === isPDF && <Check />}
                            </button>
                          ))}
                        </div>
                        <button
                          className="m-primary"
                          onClick={() => {
                            close()
                            void share(tab, pdf).catch(fail)
                          }}
                        >
                          <ShareIcon />
                          Share {pdf ? 'PDF' : KINDS[tab.kind].extensions[0].toUpperCase()}
                        </button>
                      </>
                    )}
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
                        <div className="m-hero">
                          {kindIcon(tab.kind)}
                          <b>{tab.path ? basename(tab.path) : tab.title}</b>
                          <small>{session ? 'Shared document' : tab.path ? 'On this device' : 'Not saved yet'}</small>
                        </div>
                        <div className="m-group">
                          {getEditor(id)?.find && (
                            <Row
                              icon={<Search />}
                              onClick={() => {
                                close()
                                ;(getEditor(id)?.replace ?? getEditor(id)?.find)?.()
                              }}
                            >
                              {getEditor(id)?.replace ? 'Find and replace' : 'Find'}
                            </Row>
                          )}
                          {tab.kind === 'docx' && (
                            <>
                              <Row
                                icon={<Scan />}
                                onClick={() => {
                                  close()
                                  setFocus(true)
                                }}
                              >
                                Focus mode
                              </Row>
                              <Row
                                icon={<FilePenLine />}
                                onClick={() => {
                                  close()
                                  getEditor(id)?.actions?.['mobile.review']?.()
                                }}
                              >
                                Review changes
                              </Row>
                            </>
                          )}
                        </div>
                        <div className="m-group">
                          <Row
                            icon={<ShareIcon />}
                            onClick={() => {
                              close()
                              void share(tab).catch(fail)
                            }}
                          >
                            Send a copy
                          </Row>
                          {tab.kind !== 'pdf' && (
                            <Row
                              icon={<FileDown />}
                              onClick={() => {
                                close()
                                void share(tab, true).catch(fail)
                              }}
                            >
                              Share as PDF
                            </Row>
                          )}
                          {!session && (
                            <Row icon={<Copy />} onClick={() => open('save')}>
                              {tab.path ? 'Duplicate' : 'Save document'}
                            </Row>
                          )}
                        </div>
                        <div className="m-group">
                          <Row icon={<PanelsTopLeft />} onClick={() => open('tabs')}>
                            Open tabs
                          </Row>
                          <Row icon={<Settings />} onClick={() => open('settings')}>
                            Settings
                          </Row>
                          <Row
                            icon={<X />}
                            onClick={() => {
                              close()
                              void store().closeTab(id)
                            }}
                          >
                            {session ? 'Leave document' : 'Close document'}
                          </Row>
                        </div>
                      </>
                    )}
                  </div>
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
