import { useCallback, lazy, Suspense, useEffect, useRef, useState } from 'react'
import { native, request } from './device'
import { askNatively, publishTools } from './native'
import { PRESET_THEMES } from '../lib/themeRuntime'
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
import Appearance from './Appearance'
import type { ThemeDef } from '../lib/themeRuntime'
import { Camera } from './Camera'
import { ComputerList, Computers, type Machine } from './Computers'
import { usePreviews } from '../lib/previews/usePreviews'
import { useWorkspace, getEditor, HOME_TAB_ID, type RecentFile, type DocTab } from '../state/workspace'
import { useCollab, displayName, setDisplayName } from '../collab/state'
import { KINDS, stripExtension } from '../lib/kinds'
import { basename, showError } from '../lib/platform'
import { startRecovery, flushRecovery } from '../lib/recovery'
import { persistSession, restoreSession } from '../state/workspace'
import { startAutosave, flushAutosave, autosaveBlocker, useAutosaveStatus } from '../lib/autosave'
import { available, list, send } from './files'
import { useDialogs } from '../lib/dialogs'
import { installDismissal } from './gestures'
import './mobile.css'

const PeerAvatar = lazy(() => import('../collab/cursors').then((m) => ({ default: m.PeerAvatar })))
const store = useWorkspace.getState
useWorkspace.setState({ leftOpen: {}, rightOpen: {} })
const titles = {
  create: 'New',
  settings: 'Settings',
  appearance: 'Appearance',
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
const kinds = {
  docx: 'Word document',
  xlsx: 'Spreadsheet',
  pptx: 'Presentation',
  md: 'Markdown',
  txt: 'Plain text',
}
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
  if (date.toDateString() === today.toDateString())
    return date.toLocaleTimeString(undefined, {
      hour: 'numeric',
      minute: '2-digit',
    })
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
  const [page, go] = useState<'Home' | 'Browse' | 'Shared' | 'Search'>('Home')
  const [remote, showRemote] = useState<{ machine?: Machine }>()
  const computers = <ComputerList show={(machine) => showRemote({ machine })} />
  const [files, setFiles] = useState<RecentFile[]>([])
  const [search, filter] = useState('')
  const [rows, layout] = useState(false)
  const home = page === 'Home',
    searching = page === 'Search'
  useEffect(() => {
    if (searching) void list().then(setFiles).catch(fail)
  }, [searching, recents])
  const hit = (name: string) => name.toLowerCase().includes(search.toLowerCase())
  const shown = home
    ? recents.filter((f) => !tabs.some((t) => t.path === f.path))
    : searching
      ? files.filter((f) => hit(basename(f.path)))
      : []
  const shots = usePreviews(shown)
  const shared = tabs.filter((t) => sessions[t.id])
  if (remote)
    return (
      <div className="m-library m-subpage">
        <Computers initial={remote.machine} close={() => showRemote(undefined)} />
      </div>
    )
  function searchPage() {
    filter('')
    go('Search')
  }
  return (
    <div className={searching ? 'm-library m-subpage' : 'm-library'}>
      {home ? (
        <>
          <header className="m-brand">
            <Logo size={39} variant="mark" />
            <h1>Writan</h1>
            <button className="m-circle" aria-label="Settings" onClick={() => open('settings')}>
              <Settings />
            </button>
          </header>
          <button className="m-search" onClick={searchPage}>
            <Search size={22} />
            Search files and actions
          </button>
        </>
      ) : (
        <Heading
          back
          close={searching ? () => go('Home') : undefined}
          title={page}
          action={
            page === 'Browse' ? (
              <button aria-label="Search" className="m-circle" onClick={searchPage}>
                <Search />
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
              <Row icon={<FolderOpen />} onClick={pick}>
                Open in Files
              </Row>
            </div>
            {computers}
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
            {computers}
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
            {home && tabs.length > 0 && (
              <>
                <h2>Open tabs</h2>
                <div className="m-open-tabs">
                  {tabs.map((t) => (
                    <div key={t.id}>
                      <button onClick={() => store().activate(t.id)}>
                        {kindIcon(t.kind)}
                        <span>{t.title}</span>
                        {t.dirty && <b aria-label="Unsaved">•</b>}
                      </button>
                      <button aria-label={'Close ' + t.title} onClick={() => void store().closeTab(t.id)}>
                        <X size={16} />
                      </button>
                    </div>
                  ))}
                </div>
              </>
            )}
            {home && (shown.length > 0 || !tabs.length) && (
              <div className="m-heading">
                <h2>Recent</h2>
                <button aria-label={rows ? 'Show grid' : 'Show list'} onClick={() => layout(!rows)}>
                  {rows ? <LayoutGrid /> : <List />}
                </button>
              </div>
            )}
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
              (!home || !tabs.length) &&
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
      {!searching && (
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
    </form>
  )
}

async function share(tab: DocTab, pdf = false) {
  const editor = getEditor(tab.id)
  if (!editor) throw Error('Wait for the file to finish opening.')
  if (pdf) {
    const { tabToPdf } = await import('../lib/convert')
    return send(tab.title + '.pdf', await tabToPdf(tab))
  }
  const name = tab.path ? basename(tab.path) : tab.title + '.' + KINDS[tab.kind].extensions[0]
  editor.prepareSave?.()
  await send(name, await editor.getBytes())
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
  useEffect(installDismissal, [])
  const tabs = useWorkspace((s) => s.tabs)
  const id = useWorkspace((s) => s.activeId)
  const tab = tabs.find((t) => t.id === id)
  const panels = usePanels((s) => s[id])
  const [sheet, open] = useState<Sheet | undefined>(() =>
    !native && !store().recents.length && !localStorage.getItem('mobile.welcome') ? 'welcome' : undefined,
  )
  const session = useCollab((s) => (!native || sheet === 'people' ? s[id] : undefined))
  const [focus, setFocus] = useState(false)
  const saveStatus = useAutosaveStatus((s) => s[id])
  const [typing, setTyping] = useState(false)
  const mode = useWorkspace((s) => s.theme)
  const defaultTheme = useAppearance((s) => s[mode] === 'workspace')
  const insert = useRef<((file: File) => Promise<void>) | undefined>(undefined)
  const capture = useCallback((fn: (file: File) => Promise<void>) => {
    if (native) {
      void request<string>('capture').then(async (route) => {
        if (route) await fn(new File([await (await fetch(route)).arrayBuffer()], 'Photo.jpg', { type: 'image/jpeg' }))
      }).catch(fail)
    } else {
      insert.current = fn
      open('camera')
    }
  }, [])
  const [pdf, setPdf] = useState(false)
  const page = sheet === 'settings' || sheet === 'appearance' || sheet === 'join' || sheet === 'welcome'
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
    if (native) return stop
    const resize = () => {
      const vp = window.visualViewport
      root.toggleAttribute('data-software-keyboard', !!vp && innerHeight - vp.height > 110)
      root.style.setProperty('--mobile-h', (vp?.height ?? innerHeight) + 'px')
      root.style.setProperty('--mobile-y', (vp?.offsetTop ?? 0) + 'px')
    }
    resize()
    visualViewport?.addEventListener('resize', resize)
    visualViewport?.addEventListener('scroll', resize)
    return () => {
      stop()
      visualViewport?.removeEventListener('resize', resize)
      visualViewport?.removeEventListener('scroll', resize)
    }
  }, [])
  const [restored, setRestored] = useState(false)
  const [keyboard, setKeyboard] = useState(false)
  const [canFind, setCanFind] = useState(false)
  const sharing = useCollab((s) => tabs.map((tab) => (s[tab.id] ? '1' : '0')).join(''))
  const dialog = useDialogs((s) => !!s.queue.length)
  const [presenting, setPresenting] = useState(false)
  useEffect(() => {
    const show = (event: Event) => setPresenting((event as CustomEvent<boolean>).detail)
    window.addEventListener('writanPresent', show)
    return () => window.removeEventListener('writanPresent', show)
  }, [])
  // A native alert sits over the editor, so the host keeps its header and tools underneath.
  // A panel docked beside the document in a wide window leaves the document and its tools usable.
  const panelSheet = !!panels?.leftOpen || (!!panels?.rightOpen && !panels.docked)
  const covered = presenting || !!sheet || (dialog && !native) || panelSheet
  useEffect(() => (native ? askNatively() : undefined), [])
  useEffect(() => {
    if (!native) return
    const appearance = useAppearance.getState()
    const theme = store().themeMode
    const autosave = useSettings.getState().autosave.enabled
    const selected = [...PRESET_THEMES, ...appearance.custom].find((t) => t.id === appearance[mode])
    let machines: unknown = []
    try {
      machines = JSON.parse(localStorage.getItem('mobile.computers') || '[]')
    } catch {
      /* Leave damaged records untouched. */
    }
    void request('settings', {
      colors: {
        choices: [...appearance.custom, ...PRESET_THEMES].map(({ id, name, light, dark, accent, custom, variants }) => ({
          ...(variants ? { variants } : {}),
          id,
          name,
          light,
          dark,
          accent,
          custom: !!custom,
        })),
        selected: appearance.light,
        darkSelection: appearance.dark,
        realPages: appearance.realPages,
        pdfRealPages: appearance.pdfRealPages,
      },
      theme,
      autosave,
      accent: selected?.id === 'workspace' ? '#2375f7' : selected?.accent,
      machines,
      name: displayName(),
      detect: localStorage.getItem('mobile.detect') !== 'off',
    })
  }, [])
  useEffect(() => {
    if (!native) return
    if (!restored) return
    try {
      persistSession()
    } catch {
      // A full storage quota must not keep the editor hidden.
      void request('error', { message: 'Couldn’t save open tabs for the next launch.' })
    }
  }, [restored, id, tabs])
  useEffect(() => {
    if (!native || !restored) return
    void request('state', {
      active: id,
      tabs: tabs.map(({ id, title, path, kind, dirty }, index) => ({
        id,
        title,
        path,
        kind,
        dirty,
        shared: sharing[index] === '1',
      })),
      typing,
      focus,
      covered,
      status: saveStatus?.state || '',
      canFind,
    })
  }, [restored, id, tabs, typing, focus, covered, sharing, saveStatus, canFind])
  useEffect(() => {
    if (restored && native && tab) return publishTools(id, tab.kind, keyboard, () => setCanFind(!!getEditor(id)?.find))
  }, [restored, id, tab?.kind, keyboard])
  useEffect(() => {
    if (!native) return
    let live = true
    let attempt = 0
    Object.assign(window, {
      writan: async ({ action, value, id }: { action: string; value: string | string[] | boolean; id: string }) => {
        const s = store()
        const doc = s.tabs.find((t) => t.id === id)
        const text = String(value)
        try {
          switch (action) {
            case 'keyboard':
              document.documentElement.toggleAttribute('data-software-keyboard', !!value)
              setKeyboard(!!value)
              break
            case 'open':
              if (Array.isArray(value)) await s.openPaths(value)
              break
            case 'new':
              s.newDocument(text)
              break
            case 'activate':
              if (!s.tabs.some((t) => t.id === text)) {
                await request('openFailed')
                return
              }
              s.activate(text)
              break
            case 'close':
              await s.closeTab(text)
              break
            case 'memoryWarning': {
              window.dispatchEvent(new Event('writanMemoryWarning'))
              // Keep edits, undo state for unsaved documents and live sessions intact.
              const live = useCollab.getState()
              const saves = useAutosaveStatus.getState()
              useWorkspace.setState((state) => ({
                tabs: state.tabs.map((t) =>
                  !t.path || t.id === state.activeId || t.dirty || t.recovered || t.deferred || live[t.id] || saves[t.id]?.state === 'saving'
                    ? t
                    : { ...t, bytes: null, deferred: true, loadId: t.loadId + 1 },
                ),
              }))
              break
            }
            case 'flush':
              await Promise.all([flushAutosave(), flushRecovery()])
              await request('flushed', { closing: value === 'close', background: value === 'background' })
              break
            case 'home':
              ;(document.activeElement as HTMLElement)?.blur()
              s.activate(HOME_TAB_ID)
              void flushRecovery()
              break
            case 'blur':
              ;(document.activeElement as HTMLElement)?.blur()
              break
            case 'word':
              if (id === s.activeId && Array.isArray(value)) window.dispatchEvent(new CustomEvent('wordInspector', { detail: value }))
              break
            case 'tool':
              if (id === s.activeId && text.endsWith(':Edit')) {
                ;(document.activeElement as HTMLElement)?.blur()
              }
              if (id === s.activeId)
                document.querySelector<HTMLButtonElement>('.view[data-active=true] [data-ios-tool="' + CSS.escape(text) + '"]')?.click()
              break
            case 'focus':
              setFocus(true)
              break
            case 'find':
              ;(getEditor(id)?.find ?? getEditor(id)?.replace)?.()
              break
            case 'review':
              getEditor(id)?.actions?.['mobile.review']?.()
              break
            case 'save':
              await s.save(id)
              break
            case 'saveAs':
              if (doc) {
                const ext = KINDS[doc.kind].extensions[0]
                const base = text
                  .trim()
                  .toLowerCase()
                  .endsWith('.' + ext)
                  ? text.trim().slice(0, -ext.length - 1)
                  : text.trim()
                await s.save(id, { to: await available(base + '.' + ext) })
              }
              break
            case 'export':
              if (doc) await share(doc, !!value)
              break
            case 'joinCode': {
              if (!Array.isArray(value)) break
              const current = ++attempt
              const [code, name] = value
              try {
                const { join } = await import('../collab/session')
                setDisplayName(name)
                await join(code, name.trim(), () => current !== attempt)
                if (current === attempt) await request('joined')
              } catch (e) {
                if (current === attempt) await request('joinError', { message: e instanceof Error ? e.message : String(e) })
              }
              break
            }
            case 'cancelJoin':
              attempt++
              window.dispatchEvent(new Event('cancelWritanJoin'))
              break
            case 'preferences': {
              const prefs = value as unknown as {
                theme: 'light' | 'dark' | 'system'
                colors: { choices: ThemeDef[]; selected: string; darkSelection?: string; realPages: boolean; pdfRealPages?: boolean }
                autosave: boolean
                name: string
                detect: boolean
              }
              const a = useAppearance.getState()
              const { choices, selected, realPages, pdfRealPages = false } = prefs.colors
              const custom = choices.filter((t) => t.custom)
              for (const t of a.custom) if (!custom.some((x) => x.id === t.id)) a.remove(t.id)
              for (const t of custom) {
                const previous = a.custom.find((x) => x.id === t.id)
                a.save({ ...t, variants: t.variants ?? previous?.variants })
              }
              const dark = prefs.colors.darkSelection ?? selected
              if (a.light !== selected) a.use(selected, 'light')
              if (a.dark !== dark) a.use(dark, 'dark')
              if (a.realPages !== realPages) a.setRealPages(realPages)
              if (a.pdfRealPages !== pdfRealPages) a.setPdfRealPages(pdfRealPages)
              if (s.themeMode !== prefs.theme) s.setThemeMode(prefs.theme)
              if (useSettings.getState().autosave.enabled !== prefs.autosave) useSettings.getState().setAutosave({ enabled: prefs.autosave })
              setDisplayName(prefs.name)
              localStorage.setItem('mobile.detect', prefs.detect ? 'on' : 'off')
              break
            }
            case 'camera':
            case 'join':
            case 'people':
              open(action)
              break
          }
          if (['open', 'new', 'activate'].includes(action) && store().activeId === HOME_TAB_ID && !useDialogs.getState().queue.length) {
            await request('openFailed')
          }
        } catch (e) {
          await request('error', {
            message: e instanceof Error ? e.message : String(e),
          })
        }
      },
    })
    let stopRecovery: (() => void) | undefined
    queueMicrotask(async () => {
      if (!live) return
      stopRecovery = startRecovery()
      try {
        await restoreSession(true)
      } catch {
        await request('error', { message: 'Couldn’t restore all open tabs. Your saved files are still available on Home.' })
      }
      if (live) {
        store().activate(HOME_TAB_ID)
        setRestored(true)
      }
    })
    return () => {
      live = false
      stopRecovery?.()
    }
  }, [])
  useEffect(() => {
    if (restored) void request('ready')
  }, [restored])
  const save = () =>
    tab?.path
      ? void store()
          .save(id)
          .then((ok) => {
            if (ok) close()
          })
      : open('save')
  const people = sheet === 'people' && session && (
                      <Suspense>
                        {session.peers.map((peer) => (
                          <div className="m-row" key={peer.client}>
                            <PeerAvatar peer={peer} />
                            {peer.name}
                          </div>
                        ))}
                        <p>{session.message || 'The host saves your edits.'}</p>
                      </Suspense>
                    )
  return (
    <div
      className="app mobile"
      data-ios={native || undefined}
      data-default={defaultTheme}
      data-focus={focus || undefined}
      onFocus={(e) => {
        if (e.target.matches('.wp-input,.formula-input,[contenteditable=true],textarea:not(.sg-input)')) setTyping(true)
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
        {import.meta.env.VITE_IOS === '1' || native ? null : tab ? (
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
        <Capture.Provider value={capture}>
          <div className="views">
            {tabs.map((t) => t.deferred && t.id !== id ? null : (
              <EditorSlot key={t.id} tab={t} active={t.id === id} />
            ))}
            {panelSheet && <button className="m-dismiss" aria-label="Dismiss panel" onClick={dismissPanel} />}
          </div>
        </Capture.Provider>
      </div>
      {import.meta.env.VITE_IOS === '1' ? (
        people && (
          <div className="m-backdrop" onClick={(e) => { if (e.target === e.currentTarget) close() }}>
            <section role="dialog" aria-label="People" className="m-sheet">
              <Heading title="People" close={close} />
              <div className="m-scroll">{people}</div>
            </section>
          </div>
        )
      ) : sheet === 'camera' ? (
        <Camera
          insert={insert.current}
          close={close}
          join={(c) => {
            setCode(c)
            open('join')
          }}
        />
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
                <Appearance back={() => (native ? close() : open('settings'))} />
              ) : sheet === 'welcome' ? (
                <Welcome open={open} close={close} />
              ) : (
                <>
                  <Heading
                    back={page}
                    title={sheet === 'actions' ? tab!.title : sheet === 'save' && !tab?.path ? 'Save document' : titles[sheet]}
                    close={close}
                  />
                  <div className="m-scroll" key={sheet}>
                    {sheet === 'settings' && <SettingsPage open={open} />}
                    {sheet === 'join' && <Join initial={code} close={close} />}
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
                      </>
                    )}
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
                    {people}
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
                                ;(getEditor(id)?.find ?? getEditor(id)?.replace)?.()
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
      {!native && <Dialogs sheet />}
    </div>
  )
}
