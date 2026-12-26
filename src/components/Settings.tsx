import './settings.css'
import { Bot, ChevronRight, Monitor, Copy, Download, FlaskConical, FolderOpen, GripVertical, History, Info, Keyboard, MoreHorizontal, Palette, PanelRight, Pencil, Plus, Puzzle, RotateCcw, Save, ScanText, Search, Settings2, Share, SlidersHorizontal, Trash2, X } from 'lucide-react'
import type { PointerEvent as ReactPointerEvent, KeyboardEvent as ReactKeyboardEvent, ReactNode } from 'react'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import { canSetDefaults, defaultStatus, makeDefault, openDefaultAppsSettings } from '../lib/defaults'
import { KINDS } from '../lib/kinds'
import { formatBytes as formatOcrBytes, OCR_PACK_CATALOG } from '../lib/ocr/catalog'
import { useOcrPacks } from '../lib/ocr/packs'
import { SYSTEM_OCR, systemLanguages, systemReads } from '../lib/ocr/system'
import type { CliStatus } from '../lib/platform'
import { clearAllHistory, cliStatus, confirmDialog, historyUsage, isLinux, isMac, isTauri, isWindows, openExternal, pickFolder, revealInFinder, revealLabel, saveBytesAs, setCliInstalled, showError, tildify } from '../lib/platform'
import type { FrontendStatus } from '../lib/frontend'
import { frontendStatus, loadFrontend, loadOwnFrontend, reloadWindow } from '../lib/frontend'
import type { ThemeDef } from '../lib/themes'
import { themeFile } from '../lib/themes'
import { DEFAULT_THEME_ID } from '../lib/themeRuntime'
import { PLUGINS, isBuiltIn } from '../plugins/catalog'
import { allThemes, publishedThemePath, unpublishTheme, useAppearance } from '../state/appearance'
import { enabledKinds, usePlugins } from '../state/plugins'
import type { SettingsPage, SidebarKind } from '../state/settings'
import { DEFAULT_SETTINGS, INSPECTOR_BLOCKS, PREVIEW_DELAYS, RECENT_DAYS, SIDEBAR_KINDS, useSettings } from '../state/settings'
import { INSTALL_CHOICES, offerTexInstall, refreshTex } from '../lib/tex'
import { useTex } from '../state/tex'
import { MAX_NAME, personName, setPersonName, useName } from '../state/name'
import { useSetup } from '../state/setup'
import { analyticsShownOn, setAnalytics, useAnalytics } from '../state/analytics'
import type { ShortcutDef } from '../state/shortcuts'
import { SHORTCUTS, clashes, isValidKeys, keysFor, shortcutLabel, syncMenu, useShortcuts } from '../state/shortcuts'
import { useHotkeyRecorder } from '@tanstack/react-hotkeys'
import { KEY_PLATFORM, keyCaps, keyLabel } from '../lib/keys'
import { useFolder } from '../state/folder'
import { useHaiku } from '../links/haiku'
import { setUpdateChannel, useUpdateChannel } from '../state/updateChannel'
import { isNightlyVersion } from '../lib/versions'
import { useWorkspace } from '../state/workspace'
import { formatVersionSize as formatVersionSize, useThemeEditor } from '../state/modals'
import { AddTheme } from './AddTheme'
import { ModePicker, ThemeGrid } from './ThemePicker'
import { AiPage } from './AiSettings'
import { disablePlugin, PluginRow } from './PluginList'
import type { MenuEntry } from './ui'
import { Button, Checkbox, ChoiceTiles, IconButton, KindIcon, LinkButton, Logo, Modal, PillTabs, PopoverMenu, Segmented, SettingsRow, SettingsSection, Spinner, Switch, TextField } from './ui'

const LicensesPage = lazy(() => import('./Licenses'))
const ComputersPage = lazy(() => import('./ComputersSettings').then((m) => ({ default: m.ComputersPage })))

const DELAYS = [
  { value: '1', label: '1 sec' },
  { value: '3', label: '3 sec' },
  { value: '10', label: '10 sec' },
  { value: '30', label: '30 sec' },
]

interface PageDef {
  id: SettingsPage
  label: string
  icon: ReactNode
  /** The heading it sits under in the list; the first pages have none. */
  group?: string
  /** What else the search finds it by: the settings on it. */
  keywords: string
}

const ic = { size: 15, strokeWidth: 1.75 }

const PAGES: PageDef[] = [
  { id: 'general', label: 'General', icon: <SlidersHorizontal {...ic} />, keywords: 'recent files folders default apps open with command line terminal welcome tour usage data analytics privacy' },
  { id: 'appearance', label: 'Appearance', icon: <Palette {...ic} />, keywords: 'light dark system theme themes colors app icon dock pages paper white interface frontend layout changed' },
  { id: 'shortcuts', label: 'Keyboard shortcuts', icon: <Keyboard {...ic} />, keywords: 'keys keyboard shortcuts' },
  { id: 'autosave', group: 'Documents', label: 'Autosave', icon: <Save {...ic} />, keywords: 'save automatically delay' },
  { id: 'history', group: 'Documents', label: 'Version history', icon: <History {...ic} />, keywords: 'versions copies space delete restore' },
  { id: 'sidebars', group: 'Documents', label: 'Sidebars', icon: <PanelRight {...ic} />, keywords: 'inspector blocks sections panels order hide show customise customize' },
  { id: 'ocr', group: 'Documents', label: 'Scanned PDFs', icon: <ScanText {...ic} />, keywords: 'ocr text recognition languages scans pdf' },
  { id: 'ai', group: 'Collaboration', label: 'AI agents', icon: <Bot {...ic} />, keywords: 'ai agents mcp claude code codex address background login' },
  // Files on the person's other computers need the app, which reaches them.
  ...(isTauri ? [{ id: 'computers' as const, group: 'Collaboration', label: 'Other computers', icon: <Monitor {...ic} />, keywords: 'other computers machines remote server pair pairing code tailscale tailnet folders files serve' }] : []),
  { id: 'plugins', group: 'App', label: 'Plugins', icon: <Puzzle {...ic} />, keywords: 'plugins extras latex tex formats' },
  { id: 'labs', group: 'App', label: 'Labs', icon: <FlaskConical {...ic} />, keywords: 'labs beta experimental experiments living documents group' },
  { id: 'updates', group: 'App', label: 'Updates', icon: <Download {...ic} />, keywords: 'updates stable nightly channel' },
  { id: 'about', group: 'App', label: 'About', icon: <Info {...ic} />, keywords: 'about version licenses open source privacy' },
]

/** Set while a shortcut is being recorded, so esc cancels that instead of closing Settings. */
let recording = false

/** Each page's defaults: whether it's on them now, and putting them back. */
function useRestore(page: SettingsPage): { changed: boolean; restore: () => void } | null {
  const s = useSettings()
  const mode = useWorkspace((w) => w.themeMode)
  const light = useAppearance((a) => a.light)
  const dark = useAppearance((a) => a.dark)
  const realPages = useAppearance((a) => a.realPages)
  const pdfRealPages = useAppearance((a) => a.pdfRealPages)
  const custom = useShortcuts((k) => k.custom)
  const d = DEFAULT_SETTINGS
  switch (page) {
    case 'general':
      return { changed: s.recentDays !== d.recentDays, restore: () => s.setRecentDays(d.recentDays) }
    case 'appearance':
      return {
        changed: mode !== 'system' || s.appIcon !== d.appIcon || light !== DEFAULT_THEME_ID || dark !== DEFAULT_THEME_ID || realPages || pdfRealPages,
        restore: () => {
          useWorkspace.getState().setThemeMode('system')
          s.setAppIcon(d.appIcon)
          useAppearance.getState().use(DEFAULT_THEME_ID)
          useAppearance.getState().setRealPages(false)
          useAppearance.getState().setPdfRealPages(false)
        },
      }
    case 'shortcuts':
      return { changed: Object.keys(custom).length > 0, restore: () => useShortcuts.getState().resetAll() }
    case 'autosave':
      return { changed: JSON.stringify(s.autosave) !== JSON.stringify(d.autosave), restore: () => s.setAutosave(d.autosave) }
    case 'history':
      return { changed: s.history !== d.history, restore: () => s.setHistory(d.history) }
    case 'sidebars':
      return { changed: JSON.stringify(s.sidebars) !== JSON.stringify(d.sidebars), restore: () => s.resetSidebars() }
    case 'labs':
      return { changed: JSON.stringify(s.labs) !== JSON.stringify(d.labs), restore: () => s.setLabs(d.labs) }
    case 'plugins':
      return { changed: s.previewDelay !== d.previewDelay, restore: () => s.setPreviewDelay(d.previewDelay) }
    default:
      return null
  }
}

export default function SettingsPanel() {
  const setOpen = useSettings((s) => s.setOpen)
  const page = useSettings((s) => s.page)
  const setPage = useSettings((s) => s.setPage)
  const dialog = useRef<HTMLDivElement>(null)
  const search = useRef<HTMLInputElement>(null)
  const [query, setQuery] = useState('')
  const restore = useRestore(page)

  useEffect(() => {
    dialog.current?.focus()
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !recording) {
        // Add theme and the theme editor (with its color picking) close themselves first.
        const target = e.target instanceof Element ? e.target : null
        // So does an open menu (a theme's ⋯).
        if (document.querySelector('.add-theme, .menu-backdrop, .pair-dialog') || target?.closest('[data-theme-editor]') || document.documentElement.classList.contains('theme-picking')) return
        e.stopPropagation()
        setOpen(false)
      }
      // “/” searches the settings, unless someone is typing.
      if (e.key === '/' && !recording && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const target = e.target as HTMLElement | null
        if (target?.closest('input, textarea, select, [contenteditable="true"], .add-theme, [data-theme-editor]')) return
        e.preventDefault()
        search.current?.focus()
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [setOpen])

  const q = query.trim().toLowerCase()
  const shown = PAGES.filter((p) => !q || p.label.toLowerCase().includes(q) || p.keywords.includes(q))
  const current = page === 'licenses' ? PAGES.find((p) => p.id === 'about')! : PAGES.find((p) => p.id === page)!
  let lastGroup: string | undefined

  return (
    <Modal placement="center" dim="normal" layer="sheet" onClose={() => setOpen(false)}>
      <div className="settings" role="dialog" aria-modal="true" aria-labelledby="settings-title" tabIndex={-1} ref={dialog}>
        <nav className="settings-nav" aria-label="Settings sections">
          <h2 id="settings-title" className="visually-hidden">
            Settings
          </h2>
          <label className="settings-search">
            <Search size={13} strokeWidth={1.75} />
            <input
              ref={search}
              value={query}
              placeholder="Search settings"
              aria-label="Search settings"
              onChange={(e) => setQuery(e.currentTarget.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' && shown[0]) setPage(shown[0].id)
                if (e.key === 'Escape' && query) {
                  e.stopPropagation()
                  e.nativeEvent.stopImmediatePropagation()
                  setQuery('')
                }
              }}
            />
            {!query && <kbd>/</kbd>}
          </label>
          {shown.map((p) => {
            const head = p.group !== lastGroup ? p.group : undefined
            lastGroup = p.group
            return (
              <div key={p.id} className="settings-nav-entry">
                {head && <div className="settings-nav-group">{head}</div>}
                <button type="button" className={`settings-nav-item ${current.id === p.id ? 'on' : ''}`} aria-current={current.id === p.id} onClick={() => setPage(p.id)}>
                  {p.icon}
                  {p.label}
                </button>
              </div>
            )
          })}
          {!shown.length && <p className="settings-nav-none">No settings match.</p>}
        </nav>
        <div className="settings-page">
          <header className="settings-page-header">
            <span className="settings-crumbs">
              <Settings2 size={13} strokeWidth={1.75} />
              <span>Settings</span>
              <ChevronRight size={13} className="settings-crumb-sep" />
              {page === 'licenses' ? (
                <>
                  <button type="button" className="settings-crumb-link" onClick={() => setPage('about')}>
                    About
                  </button>
                  <ChevronRight size={13} className="settings-crumb-sep" />
                  <h3>Open-source licenses</h3>
                </>
              ) : (
                <h3>{current.label}</h3>
              )}
            </span>
            {restore && (
              <IconButton
                label="Restore defaults"
                disabled={!restore.changed}
                onClick={() =>
                  void confirmDialog(`${current.label} goes back to how it was when Writan was new.`, { title: `Restore the defaults for ${current.label}?`, okLabel: 'Restore' }).then(
                    (ok) => ok && restore.restore(),
                  )
                }
              >
                <RotateCcw size={15} />
              </IconButton>
            )}
            <IconButton label="Close (Esc)" onClick={() => setOpen(false)}>
              <X size={16} />
            </IconButton>
          </header>
          <div className="settings-scroll" key={page}>
            <div className="settings-column">
              {page === 'general' && <GeneralPage />}
              {page === 'appearance' && <AppearancePage />}
              {page === 'shortcuts' && <ShortcutsPage />}
              {page === 'autosave' && <AutosavePage />}
              {page === 'history' && <HistoryPage />}
              {page === 'sidebars' && <SidebarsPage />}
              {page === 'ocr' && (SYSTEM_OCR ? <SystemOcr /> : <OfflineOcr />)}
              {page === 'ai' && <AiPage />}
              {page === 'computers' && (
                <Suspense fallback={<Spinner />}>
                  <ComputersPage />
                </Suspense>
              )}
              {page === 'plugins' && <PluginsPage />}
              {page === 'labs' && <LabsPage />}
              {page === 'updates' && <UpdatesPage />}
              {page === 'about' && <AboutPage />}
              {page === 'licenses' && (
                <Suspense fallback={<Spinner />}>
                  <LicensesPage />
                </Suspense>
              )}
            </div>
          </div>
        </div>
      </div>
    </Modal>
  )
}

/** A file type's gray icon, in Settings' lists of file types. */
export function KindTile({ kind }: { kind: string }) {
  return (
    <span className="kind-tile" aria-hidden>
      <KindIcon kind={kind} size={15} />
    </span>
  )
}

function GeneralPage() {
  const setOpen = useSettings((s) => s.setOpen)
  return (
    <>
      <SettingsSection title="You">
        <NameRow />
      </SettingsSection>

      <SettingsSection title="Files">
        <RecentFilesRows />
        <CommandLineRow />
      </SettingsSection>

      <DefaultAppsSection />

      <SettingsSection title="Help">
        <SettingsRow label="Welcome tour" hint="Show the first-run screen again.">
          <Button onClick={() => (setOpen(false), useSetup.getState().show())}>Show the tour again</Button>
        </SettingsRow>
        <UsageDataRow />
      </SettingsSection>
    </>
  )
}

/** Kept when they leave the field, press return or close Settings, so others don't see it half typed. */
function NameRow() {
  const name = useName((s) => s.name)
  // Null until they type, so closing Settings can't put back a name that has changed since it opened.
  const [draft, setDraft] = useState<string | null>(null)
  const latest = useRef(draft)
  latest.current = draft
  const save = () => {
    if (latest.current === null) return
    if (latest.current.trim() !== personName()) setPersonName(latest.current)
    setDraft(null)
  }
  useEffect(() => save, [])
  return (
    <SettingsRow label="Your name" hint="Signs your comments and tracked changes, and shows to people you share with.">
      <TextField
        aria-label="Your name"
        placeholder="Not set"
        autoComplete="name"
        maxLength={MAX_NAME}
        value={draft ?? name}
        onChange={(e) => setDraft(e.currentTarget.value)}
        onBlur={save}
        onKeyDown={(e) => e.key === 'Enter' && !e.nativeEvent.isComposing && save()}
      />
    </SettingsRow>
  )
}

const PRIVACY_URL = 'https://github.com/elijahroizman/writan/blob/main/PRIVACY.md'

/** Anonymous usage analytics (state/analytics.ts). Until someone chooses, it shows the default for where they are. */
function UsageDataRow() {
  const choice = useAnalytics((s) => s.choice)
  const on = analyticsShownOn(choice)
  return (
    <SettingsRow
      label="Help make Writan better"
      hint={
        <>
          Send anonymous usage data. Never your documents or their names.{' '}
          <LinkButton onClick={() => void openExternal(PRIVACY_URL)}>What Writan collects</LinkButton>
        </>
      }
    >
      <Switch checked={on} onChange={setAnalytics} label="Help make Writan better" />
    </SettingsRow>
  )
}

/** macOS and Windows read scans with their own recognition, in the languages chosen here. */
function SystemOcr() {
  const { selectedLangs, setSelectedLangs } = useOcrPacks()
  // Only the languages the system reads. Every language shows outside the app, which has no system to ask.
  const [tags, setTags] = useState<string[]>()
  useEffect(() => {
    if (isTauri) void systemLanguages().then(setTags, () => {})
  }, [])
  const packs = tags ? OCR_PACK_CATALOG.filter((pack) => systemReads(pack.code, tags)) : isTauri ? [] : OCR_PACK_CATALOG
  const shown = selectedLangs.filter((code) => packs.some((pack) => pack.code === code))
  return (
    <SettingsSection
      title="Languages"
      hint={`Writan reads the text of scanned pages with the text recognition built into ${isMac ? 'macOS' : 'Windows'}.`}
      data-testid="settings-ocr-packs"
      aria-label="Text in scanned PDFs"
    >
      {packs.map((pack) => {
        const selected = selectedLangs.includes(pack.code)
        return (
          <SettingsRow
            key={pack.code}
            label={
              <Checkbox
                checked={selected}
                disabled={selected && shown.length === 1}
                label={pack.name}
                onChange={(on) => setSelectedLangs(on ? [...selectedLangs, pack.code] : selectedLangs.filter((code) => code !== pack.code))}
              />
            }
            hint={pack.nativeName !== pack.name && <bdi>{pack.nativeName}</bdi>}
          />
        )
      })}
    </SettingsSection>
  )
}

function OfflineOcr() {
  const { selectedLangs, setSelectedLangs, installed, totalBytes, progress, refreshPacks, downloadPack, cancelDownload, removePack } = useOcrPacks()
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [removing, setRemoving] = useState<Record<string, boolean>>({})
  const report = (code: string, error: unknown) => {
    if (!(error instanceof DOMException && error.name === 'AbortError')) {
      setErrors((state) => ({ ...state, [code]: error instanceof Error ? error.message : String(error) }))
    }
  }

  useEffect(() => {
    void refreshPacks().catch((err) => report('inventory', err))
  }, [refreshPacks])

  const updatePack = async (code: string, action: 'download' | 'cancel' | 'remove') => {
    setErrors((state) => ({ ...state, [code]: '' }))
    if (action === 'remove') setRemoving((state) => ({ ...state, [code]: true }))
    try {
      if (action === 'download') await downloadPack(code)
      else if (action === 'cancel') await cancelDownload(code)
      else await removePack(code)
    } catch (err) {
      report(code, err)
    } finally {
      if (action === 'remove') setRemoving((state) => ({ ...state, [code]: false }))
    }
  }

  return (
    <SettingsSection
      title="Languages"
      hint={`Writan reads the text of scanned pages on this device. English is built in; others download once.${totalBytes > 0 ? ` ${formatOcrBytes(totalBytes)} downloaded.` : ''}`}
      data-testid="settings-ocr-packs"
      aria-label="Text in scanned PDFs"
    >
      {errors.inventory && (
        <p className="settings-row settings-hint error" role="alert">
          {errors.inventory}
        </p>
      )}
      {OCR_PACK_CATALOG.map((pack) => {
        const selected = selectedLangs.includes(pack.code)
        const cached = installed.find((entry) => entry.code === pack.code)
        const download = progress[pack.code]
        const action = download ? 'cancel' : cached?.sha256Verified ? 'remove' : 'download'
        return (
          <SettingsRow
            key={pack.code}
            label={
              <Checkbox
                checked={selected}
                disabled={selected && selectedLangs.length === 1}
                label={pack.name}
                onChange={(on) => {
                  setSelectedLangs(on ? [...selectedLangs, pack.code] : selectedLangs.filter((code) => code !== pack.code))
                  // A chosen language is downloaded right away, so scans can use it offline.
                  if (on && action === 'download') void updatePack(pack.code, 'download')
                }}
              />
            }
            hint={
              <>
                <bdi>{pack.nativeName}</bdi>
                {cached?.builtIn ? ', built in' : <>, {formatOcrBytes(pack.size)}{cached?.sha256Verified && ', downloaded'}</>}
                {download && (
                  <>
                    <br />
                    <progress aria-label={`Downloading ${pack.name}`} value={download.received} max={download.total} /> {formatOcrBytes(download.received)} downloaded
                  </>
                )}
                {errors[pack.code] && (
                  <>
                    <br />
                    <span role="alert">{errors[pack.code]}</span>
                  </>
                )}
              </>
            }
          >
            {!cached?.builtIn && (
              <Button aria-label={`${action} ${pack.name} pack`} disabled={removing[pack.code]} onClick={() => void updatePack(pack.code, action)}>
                {action === 'download' ? 'Download' : action === 'cancel' ? 'Cancel' : 'Remove'}
              </Button>
            )}
          </SettingsRow>
        )
      })}
    </SettingsSection>
  )
}

/** Which releases this copy updates to (src/state/updateChannel.ts). */
function UpdatesPage() {
  const channel = useUpdateChannel()
  const onNightly = isNightlyVersion(__APP_VERSION__)
  return (
    <SettingsSection title="Updates">
      <SettingsRow
        label="Channel"
        hint={
          <>
            Stable gets tested releases. Nightly gets new features first, and may break things.
            {channel === 'stable' && onNightly && ' This nightly moves to the next stable release newer than it.'}
          </>
        }
      >
        <Segmented
          value={channel}
          options={[
            { value: 'stable', label: 'Stable' },
            { value: 'nightly', label: 'Nightly' },
          ]}
          onChange={setUpdateChannel}
        />
      </SettingsRow>
    </SettingsSection>
  )
}

function AboutPage() {
  const setPage = useSettings((s) => s.setPage)
  return (
    <SettingsSection title="Writan">
      <SettingsRow label="Version" hint={__APP_VERSION__}>
        <Logo size={28} />
      </SettingsRow>
      <SettingsRow label="Privacy" hint="What Writan sends, and what it never does.">
        <Button onClick={() => void openExternal(PRIVACY_URL)}>Read</Button>
      </SettingsRow>
      <SettingsRow label="Open-source licenses" hint="PDFium, CodeMirror, the Carlito, Caladea and Liberation fonts, and more.">
        <Button onClick={() => setPage('licenses')}>View licenses</Button>
      </SettingsRow>
    </SettingsSection>
  )
}

/** The `writan` command: installed from here on a Mac, by the installer on Windows and Linux. */
function CommandLineRow() {
  const [status, setStatus] = useState<CliStatus | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    void cliStatus().then(setStatus)
  }, [])
  if (!status || (!status.supported && !status.installed)) return null
  const toggle = async () => {
    setBusy(true)
    try {
      await setCliInstalled(!status.installed)
    } catch (err) {
      await showError(String(err), status.installed ? 'Couldn’t remove the command' : 'Couldn’t install the command')
    } finally {
      setStatus(await cliStatus())
      setBusy(false)
    }
  }
  const update = async () => {
    setBusy(true)
    try {
      await setCliInstalled(true)
    } catch (err) {
      await showError(String(err), 'Couldn’t update the command')
    } finally {
      setStatus(await cliStatus())
      setBusy(false)
    }
  }
  return (
    <SettingsRow
      label="Command line"
      hint={
        status.taken ? (
          `Something else is already at ${status.path}.`
        ) : status.outdated ? (
          <>
            This older <code>writan</code> only opens files. Update it for <code>writan status</code> and <code>writan mcp</code>.
          </>
        ) : status.installed ? (
          <>
            <code>writan .</code> opens the folder you’re in, <code>writan status</code> shows what’s running. Installed at {status.path}.
          </>
        ) : (
          <>
            Open files and folders from a terminal with <code>writan</code>.{status.supported && ' Asks for your password.'}
          </>
        )
      }
    >
      {status.supported && !status.taken && (
        <Button disabled={busy} onClick={() => void (status.outdated ? update() : toggle())}>
          {status.outdated ? 'Update command' : status.installed ? 'Remove command' : 'Install command'}
        </Button>
      )}
    </SettingsRow>
  )
}

/** Home's Recent list: how long things stay, and clearing it. */
function RecentFilesRows() {
  const recentDays = useSettings((s) => s.recentDays)
  const setRecentDays = useSettings((s) => s.setRecentDays)
  const files = useWorkspace((s) => s.recents.length)
  const folders = useFolder((s) => s.recent.length)
  const count = files + folders
  return (
    <>
      <SettingsRow label="Keep recent files" hint="How long Home lists a file or folder after you last open it.">
        <Segmented value={String(recentDays)} options={RECENT_DAYS.map((d) => ({ value: String(d), label: d === 1 ? '1 day' : `${d} days` }))} onChange={(v) => setRecentDays(Number(v))} />
      </SettingsRow>
      <SettingsRow
        label="Recent list"
        hint={count ? `${count === 1 ? (files ? '1 file' : '1 folder') : `${count} ${folders ? 'files and folders' : 'files'}`} on Home. Clearing leaves the files where they are.` : 'Nothing on Home yet.'}
      >
        <Button disabled={!count} onClick={() => useWorkspace.getState().clearRecents()}>
          Clear file history
        </Button>
      </SettingsRow>
    </>
  )
}

/** Which file types open in Writan, and a button for each that doesn't. */
function DefaultAppsSection() {
  const plugins = usePlugins((s) => s.enabled)
  const kinds = enabledKinds(plugins)
  const [status, setStatus] = useState<Record<string, boolean | null>>({})
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const requestId = useRef(0)
  const loaded = useRef(false)
  const key = kinds.map((k) => k.id).join()

  const refresh = () => {
    const id = ++requestId.current
    if (!loaded.current) setLoading(true)
    void defaultStatus(kinds.map((k) => k.id)).then(
      (next) => {
        if (requestId.current !== id) return
        loaded.current = true
        setStatus(next)
        setError(null)
        setLoading(false)
      },
      (err) => {
        if (requestId.current !== id) return
        loaded.current = true
        setError(err instanceof Error ? err.message : String(err))
        setLoading(false)
      },
    )
  }

  useEffect(() => {
    if (!canSetDefaults) return
    refresh()
    // Windows: the user picks in Settings, then comes back.
    window.addEventListener('focus', refresh)
    return () => {
      requestId.current++
      window.removeEventListener('focus', refresh)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key])

  const set = async (ids: string[]) => {
    setBusy(true)
    try {
      await makeDefault(ids)
    } catch (err) {
      await showError(String(err))
    } finally {
      setBusy(false)
      refresh()
    }
  }

  const openWindowsSettings = async () => {
    setBusy(true)
    try {
      await openDefaultAppsSettings()
    } catch (err) {
      await showError(String(err))
    } finally {
      setBusy(false)
      refresh()
    }
  }

  if (!canSetDefaults) return null
  const missing = kinds.filter((k) => status[k.id] === false).map((k) => k.id)
  const hasUnknown = !loading && kinds.some((k) => status[k.id] == null)
  const detectionFailed = !loading && (error !== null || hasUnknown)
  return (
    <SettingsSection
      title="Default apps"
      hint={isMac ? 'Files you double-click in Finder open in Writan.' : isLinux ? 'Files you double-click in your file manager open in Writan.' : 'Windows asks you to confirm each one in its Settings.'}
      actions={
        isWindows && detectionFailed ? (
          <Button disabled={busy} onClick={() => void openWindowsSettings()}>
            Open Windows Default Apps
          </Button>
        ) : (
          missing.length > 1 && (
            <Button disabled={busy} onClick={() => void set(missing)}>
              Make Writan the default for all
            </Button>
          )
        )
      }
    >
      {loading && (
        <p className="settings-row settings-hint" role="status">
          Checking default apps…
        </p>
      )}
      {!loading && error && (
        <p className="settings-row settings-hint error" role="alert">
          Couldn’t check current default apps ({error}).{isWindows ? ' You can still open Windows Default Apps to choose Writan.' : ''}
        </p>
      )}
      {!loading && !error && hasUnknown && (
        <p className="settings-row settings-hint" role="status">
          Couldn’t detect the current default app for {kinds.every((k) => status[k.id] == null) ? 'these' : 'some'} file types.{isWindows ? ' You can still open Windows Default Apps to choose Writan.' : ''}
        </p>
      )}
      <div className="default-apps">
        {kinds.map((k) => (
          <div key={k.id} className="default-app">
            <KindTile kind={k.id} />
            <span className="default-app-name">
              {k.label} <span className="faint">{k.extensions.map((e) => `.${e}`).join(' ')}</span>
            </span>
            {status[k.id] === true ? (
              <span className="faint">Opens in Writan</span>
            ) : (
              <Button disabled={busy || loading} onClick={() => void set([k.id])}>
                Make default
              </Button>
            )}
          </div>
        ))}
      </div>
    </SettingsSection>
  )
}

function PluginsPage() {
  return (
    <SettingsSection title="Plugins" hint="Off until you turn them on. Some download once.">
      <OptionalPlugins />
    </SettingsSection>
  )
}

/** The optional plugins (catalog.ts), each off until its switch downloads and turns it on. */
function OptionalPlugins() {
  const enabled = usePlugins((s) => s.enabled)
  const progress = usePlugins((s) => s.progress)
  const { enable } = usePlugins.getState()
  return (
    <>
      {PLUGINS.filter((p) => !isBuiltIn(p)).map((p) => (
        <PluginRow
          key={p.id}
          plugin={p}
          control={
            progress[p.id] ? (
              <Spinner size={16} />
            ) : (
              <Switch label={`Use ${p.name}`} checked={!!enabled[p.id]} onChange={(on) => void (on ? enable(p.id) : disablePlugin(p.id))} />
            )
          }
        >
          <LinkButton title={p.homepage} onClick={() => void openExternal(p.homepage)}>
            {linkText(p.homepage)}
          </LinkButton>
          {p.services?.includes('tex') && enabled[p.id] && <TexSettings />}
        </PluginRow>
      ))}
    </>
  )
}

/** Under LaTeX: which TeX compiles, and how soon after typing stops. */
function TexSettings() {
  const status = useTex((s) => s.status)
  const installing = useTex((s) => s.installing)
  const previewDelay = useSettings((s) => s.previewDelay)
  const setPreviewDelay = useSettings((s) => s.setPreviewDelay)
  useEffect(() => void refreshTex(), [])
  return (
    <div className="plugin-extra">
      <div className="plugin-extra-row">
        <span className="settings-hint">
          {installing
            ? 'Installing TeX…'
            : !status
            ? 'Looking for TeX…'
            : status.installed
              ? `Compiles with ${status.distribution ?? 'TeX'} (${status.engines.join(', ')}).`
              : 'TeX isn’t installed, so documents can’t compile.'}
        </span>
        {installing ? (
          <Button onClick={() => useTex.setState({ offer: true })}>Show progress</Button>
        ) : (
          status &&
          !status.installed &&
          INSTALL_CHOICES.length > 0 && (
            <Button onClick={() => void offerTexInstall()}>Install TeX…</Button>
          )
        )}
      </div>
      <div className="plugin-extra-row">
        <span className="settings-hint">Update the PDF after you stop typing for</span>
        <Segmented
          value={String(previewDelay)}
          options={PREVIEW_DELAYS.map((d) => ({ value: String(d), label: `${d} sec` }))}
          onChange={(v) => setPreviewDelay(Number(v))}
        />
      </div>
    </div>
  )
}

/** A plugin's homepage as a short link: its site's name, or “Source on GitHub”. */
function linkText(url: string) {
  const host = new URL(url).hostname.replace(/^www\./, '')
  return host === 'github.com' ? 'Source on GitHub' : host
}

function LabsPage() {
  const error = useHaiku((s) => s.error)
  const labs = useSettings((s) => s.labs)
  const setLabs = useSettings((s) => s.setLabs)
  return (
    <SettingsSection title="Beta" hint="These features are experimental. They can change, break or go away at any time.">
      <SettingsRow label="Living Documents" hint="When a number changes in Excel, sentences about it in Word and PowerPoint are rewritten to match. Claude Haiku works out which ones by reading the text and numbers in files open from the same folder, through your Claude Code. Group in the title bar changes which files.">
        <Switch label="Living Documents" checked={labs.livingDocuments} onChange={(livingDocuments) => setLabs({ livingDocuments })} />
      </SettingsRow>
      {labs.livingDocuments && error && <SettingsRow label="Not working" hint={error} />}
    </SettingsSection>
  )
}

function AutosavePage() {
  const autosave = useSettings((s) => s.autosave)
  const setAutosave = useSettings((s) => s.setAutosave)
  const plugins = usePlugins((s) => s.enabled)

  return (
    <SettingsSection title="Autosave">
      <SettingsRow label="Save automatically" hint={`Files that already have a place save a few seconds after you stop editing. New ones wait for ${keyLabel('Mod+S')}.`}>
        <Switch label="Autosave" checked={autosave.enabled} onChange={(enabled) => setAutosave({ enabled })} />
      </SettingsRow>

      <fieldset className="settings-fields" disabled={!autosave.enabled}>
        <SettingsRow label="Save after you stop editing for" hint="If you keep going, it still saves every 30 seconds.">
          <Segmented value={String(autosave.delay)} options={DELAYS} onChange={(v) => setAutosave({ delay: Number(v) })} disabled={!autosave.enabled} />
        </SettingsRow>

        <SettingsRow column bare label="Autosave these files" hint="Files you untick wait for Save.">
          <div className="kind-checks">
            {enabledKinds(plugins).map((k) => (
              <Checkbox key={k.id} checked={autosave.kinds[k.id] !== false} onChange={(on) => setAutosave({ kinds: { ...autosave.kinds, [k.id]: on } })} label={k.short} />
            ))}
          </div>
        </SettingsRow>
      </fieldset>
    </SettingsSection>
  )
}

/** Version history: on or off, and how much room it takes. */
function HistoryPage() {
  const history = useSettings((s) => s.history)
  const setHistory = useSettings((s) => s.setHistory)
  const [usage, setUsage] = useState<number | null>(null)
  useEffect(() => {
    void historyUsage()
      .then(setUsage)
      .catch(() => setUsage(null))
  }, [])
  const clear = async () => {
    const ok = await confirmDialog('Every earlier version of every file is deleted. The files themselves aren’t touched.', { title: 'Delete all version history?', okLabel: 'Delete', danger: true })
    if (!ok) return
    try {
      await clearAllHistory()
      setUsage(0)
    } catch (err) {
      await showError(String(err))
    }
  }
  return (
    <SettingsSection title="Version history">
      <SettingsRow label="Keep versions" hint="A copy each time a file is saved, kept on the computer it’s on. Older ones thin out over time.">
        <Switch label="Version history" checked={history} onChange={setHistory} />
      </SettingsRow>
      <SettingsRow label="Space used" hint={usage === null ? '…' : usage === 0 ? 'Nothing yet.' : `${formatVersionSize(usage)} for every file’s versions.`}>
        <Button variant="danger" disabled={!usage} onClick={() => void clear()}>
          Delete all versions
        </Button>
      </SettingsRow>
    </SettingsSection>
  )
}

function initialSidebarKind(): SidebarKind {
  const ws = useWorkspace.getState()
  const active = ws.tabs.find((t) => t.id === ws.activeId)?.kind
  if (active === 'csv') return 'xlsx'
  if (active && (SIDEBAR_KINDS as readonly string[]).includes(active)) return active as SidebarKind
  return 'docx'
}

/** Per document type: reorder and show or hide the inspector's blocks. */
function SidebarsPage() {
  const [kind, setKind] = useState<SidebarKind>(initialSidebarKind)
  const config = useSettings((s) => s.sidebars[kind])
  const setSidebar = useSettings((s) => s.setSidebar)
  const resetSidebar = useSettings((s) => s.resetSidebar)
  const [dragging, setDragging] = useState<string | null>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const orderRef = useRef(config.order)
  orderRef.current = config.order
  const hiddenRef = useRef(config.hidden)
  hiddenRef.current = config.hidden
  const dragCleanup = useRef<(() => void) | null>(null)

  useEffect(() => () => dragCleanup.current?.(), [])

  const defs = INSPECTOR_BLOCKS[kind]
  const byId = new Map(defs.map((d) => [d.id, d]))
  const hidden = new Set(config.hidden)
  const canReorder = config.order.length > 1
  const kindDefault = DEFAULT_SETTINGS.sidebars[kind]
  const kindChanged =
    config.hidden.length !== kindDefault.hidden.length ||
    config.order.some((id, i) => id !== kindDefault.order[i]) ||
    config.hidden.some((id, i) => id !== kindDefault.hidden[i])

  const move = (id: string, to: number) => {
    const cur = orderRef.current
    const from = cur.indexOf(id)
    const clamped = Math.max(0, Math.min(cur.length - 1, to))
    if (from === -1 || from === clamped) return
    const next = [...cur]
    next.splice(from, 1)
    next.splice(clamped, 0, id)
    orderRef.current = next
    setSidebar(kind, { order: next, hidden: hiddenRef.current })
  }

  const toggle = (id: string, on: boolean) => {
    const next = on ? config.hidden.filter((h) => h !== id) : [...config.hidden, id]
    setSidebar(kind, { order: config.order, hidden: next })
  }

  const startDrag = (id: string, e: ReactPointerEvent<HTMLButtonElement>) => {
    if (!canReorder || e.button !== 0) return
    e.preventDefault()
    dragCleanup.current?.()
    const handle = e.currentTarget
    const pointerId = e.pointerId
    try {
      handle.setPointerCapture(pointerId)
    } catch {}
    setDragging(id)
    const onMove = (ev: PointerEvent) => {
      const list = listRef.current
      if (!list) return
      const rows = Array.from(list.querySelectorAll<HTMLElement>('[data-block-row]'))
      const curIdx = orderRef.current.indexOf(id)
      if (curIdx === -1 || rows.length !== orderRef.current.length) return
      let target = curIdx
      while (target > 0) {
        const r = rows[target - 1].getBoundingClientRect()
        if (ev.clientY < r.top + r.height / 2) target--
        else break
      }
      while (target < rows.length - 1) {
        const r = rows[target + 1].getBoundingClientRect()
        if (ev.clientY > r.top + r.height / 2) target++
        else break
      }
      if (target !== curIdx) move(id, target)
    }
    const end = () => {
      setDragging(null)
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
      try {
        if (handle.hasPointerCapture(pointerId)) handle.releasePointerCapture(pointerId)
      } catch {}
      dragCleanup.current = null
    }
    dragCleanup.current = end
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', end)
    window.addEventListener('pointercancel', end)
  }

  const onHandleKey = (id: string, index: number, e: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (!canReorder) return
    let to: number | null = null
    if (e.key === 'ArrowUp') to = index - 1
    else if (e.key === 'ArrowDown') to = index + 1
    else if (e.key === 'Home') to = 0
    else if (e.key === 'End') to = config.order.length - 1
    if (to === null) return
    e.preventDefault()
    const clamped = Math.max(0, Math.min(config.order.length - 1, to))
    if (clamped === index) return
    const handle = e.currentTarget
    move(id, clamped)
    requestAnimationFrame(() => handle.focus())
  }

  return (
    <>
      <div className="sidebar-kinds">
        <PillTabs
          label="Document type"
          value={kind}
          onChange={(next) => {
            dragCleanup.current?.()
            setKind(next)
          }}
          options={SIDEBAR_KINDS.map((k) => ({
            value: k,
            label: (
              <>
                <KindIcon kind={k} size={14} />
                <span>{KINDS[k]?.prose ?? k}</span>
              </>
            ),
          }))}
        />
        <Button variant="quiet" disabled={!kindChanged} onClick={() => resetSidebar(kind)}>
          Reset to default
        </Button>
      </div>
      <SettingsSection title="Inspector" hint="Drag to reorder, or hide blocks you don’t use.">
        <div className="sidebar-blocks-list" ref={listRef}>
          {config.order.map((id, index) => {
            const def = byId.get(id)
            if (!def) return null
            const shown = !hidden.has(id)
            return (
              <div
                key={id}
                data-block-row={id}
                className={`sidebar-block-row ${shown ? '' : 'off'} ${dragging === id ? 'dragging' : ''}`}
              >
                <button
                  type="button"
                  className="sidebar-drag"
                  disabled={!canReorder}
                  aria-label={`Reorder ${def.label}`}
                  aria-roledescription="reorder handle"
                  title={canReorder ? 'Drag or press Up/Down to reorder' : undefined}
                  onPointerDown={(e) => startDrag(id, e)}
                  onKeyDown={(e) => onHandleKey(id, index, e)}
                >
                  <GripVertical size={14} />
                </button>
                <span className="sidebar-block-label">
                  <span className="sidebar-block-name">{def.label}</span>
                  {def.when && <span className="sidebar-block-ctx">{def.when}</span>}
                </span>
                <Switch checked={shown} onChange={(on) => toggle(id, on)} label={`Show ${def.label}`} />
              </div>
            )
          })}
        </div>
      </SettingsSection>
    </>
  )
}

function AppearancePage() {
  const appIcon = useSettings((s) => s.appIcon)
  const setAppIcon = useSettings((s) => s.setAppIcon)
  const appearance = useWorkspace((s) => s.theme)
  const light = useAppearance((s) => s.light)
  const dark = useAppearance((s) => s.dark)
  const custom = useAppearance((s) => s.custom)
  const { remove } = useAppearance.getState()
  const published = useAppearance((s) => s.published)
  const omarchy = useAppearance((s) => s.omarchy)
  const themesDir = useAppearance((s) => s.themesDir)
  const realPages = useAppearance((s) => s.realPages)
  const pdfRealPages = useAppearance((s) => s.pdfRealPages)
  const [adding, setAdding] = useState(false)
  const themes = allThemes(custom, published, omarchy)
  const current = themes.find((t) => t.id === (appearance === 'dark' ? dark : light)) ?? themes[0]

  return (
    <>
      <SettingsSection title="Appearance">
        <SettingsRow label="Light and dark" hint={keysFor('toggle-theme') ? `System follows your computer. ${shortcutLabel('toggle-theme')} switches.` : 'System follows your computer.'}>
          <ModePicker />
        </SettingsRow>

        <SettingsRow label="Dark pages in dark mode" hint="Word, PowerPoint, Excel and PDF pages turn dark, with their colors worked out to read. Off, they stay white, as they print.">
          <Switch label="Dark pages in dark mode" checked={!realPages} onChange={(on) => useAppearance.getState().setRealPages(!on)} />
        </SettingsRow>

        {!realPages && (
          <SettingsRow label="Dark PDF pages" hint="Off, PDFs stay white while other documents turn dark.">
            <Switch label="Dark PDF pages" checked={!pdfRealPages} onChange={(on) => useAppearance.getState().setPdfRealPages(!on)} />
          </SettingsRow>
        )}

        <SettingsRow label="App icon" hint={!isTauri ? 'Changes the icon in the desktop app.' : isMac ? 'Shown in the Dock and Finder.' : 'Shown on the window, taskbar and launcher.'}>
          <ChoiceTiles
            label="App icon"
            value={appIcon}
            onChange={setAppIcon}
            options={[
              { value: 'dark', label: 'Dark', icon: <Logo variant="dark" size={32} /> },
              { value: 'blue', label: 'Accent', icon: <Logo variant="blue" size={32} /> },
              { value: 'light', label: 'Light', icon: <Logo variant="light" size={32} /> },
            ]}
          />
        </SettingsRow>
      </SettingsSection>

      <SettingsSection
        title="Themes"
        className="theme-section"
        actions={
          <>
            <Button variant="quiet" onClick={() => setAdding(true)}>
              <Download size={14} /> Add theme
            </Button>
            <Button variant="quiet" title="Starts as a copy of the theme you’re using" onClick={() => useThemeEditor.getState().open(copyOf(current), false)}>
              <Plus size={14} /> Create theme
            </Button>
          </>
        }
      >
        {adding && <AddTheme onClose={() => setAdding(false)} />}
        <ThemeGrid
          themes={themes}
          extra={(t) => (
            <>
              {t.published && isTauri && themesDir && (
                <IconButton label={`From the themes folder. ${revealLabel}`} size="sm" onClick={() => void revealTheme(themesDir, t)}>
                  <FolderOpen size={13} />
                </IconButton>
              )}
              <ThemeMenu
                name={t.name}
                items={[
                  ...(t.custom ? [{ label: 'Edit…', icon: <Pencil size={14} />, onSelect: () => useThemeEditor.getState().open(t, true) }] : []),
                  { label: 'Duplicate and edit…', icon: <Copy size={14} />, onSelect: () => useThemeEditor.getState().open(copyOf(t), false) },
                  { label: 'Export…', icon: <Share size={14} />, onSelect: () => void exportTheme(t) },
                  ...(t.published && isTauri && themesDir ? [{ label: revealLabel, icon: <FolderOpen size={14} />, onSelect: () => void revealTheme(themesDir, t) }] : []),
                  ...(t.custom || (t.published && isTauri)
                    ? [
                        {
                          label: 'Delete',
                          icon: <Trash2 size={14} />,
                          danger: true,
                          onSelect: () => void deleteTheme(t, remove),
                        },
                      ]
                    : []),
                ]}
              />
            </>
          )}
        />
        {isTauri && themesDir && (
          <SettingsRow
            label="Themes folder"
            hint={
              <>
                Themes saved here show up as you save them. A picture beside a theme, like <code>dusk.jpg</code> beside <code>dusk.json</code>, becomes its background.
              </>
            }
          >
            <Button onClick={() => void revealInFinder(themesDir)}>
              <FolderOpen size={14} /> {isMac ? 'Show in Finder' : 'Show folder'}
            </Button>
          </SettingsRow>
        )}
      </SettingsSection>

      {isTauri && <InterfaceSection />}
    </>
  )
}

/**
 * A changed frontend (lib/frontend.ts): an agent can rebuild any part of Writan's interface from
 * its source. Themes above are for colors; this says which interface is in use and switches.
 */
function InterfaceSection() {
  const [status, setStatus] = useState<FrontendStatus | null>(null)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    void frontendStatus().then(setStatus, (err) => console.warn('Interface', err))
  }, [])
  if (!status) return null
  const run = async (change: () => Promise<unknown>) => {
    setBusy(true)
    try {
      await change()
      await reloadWindow()
    } catch (err) {
      await showError(String((err as Error)?.message ?? err), 'Couldn’t change the interface')
      setBusy(false)
    }
  }
  const load = (folder: string) => void run(() => loadFrontend(folder))
  const changed = status.inUse || status.waiting
  return (
    <SettingsSection title="Interface">
      <SettingsRow
        label={status.inUse ? 'Changed interface' : 'Writan’s own'}
        hint={
          status.inUse ? (
            <>
              From {tildify(status.folder ?? '')}. Holding Shift while Writan starts goes back to its own.
            </>
          ) : (
            (status.note ?? 'Ask an agent to move a sidebar, reshape the tabs or change anything else in the interface.')
          )
        }
      >
        {changed ? (
          <Button disabled={busy} onClick={() => void run(loadOwnFrontend)}>
            Use Writan’s own
          </Button>
        ) : (
          <>
            {status.folder && (
              <Button disabled={busy} onClick={() => load(status.folder as string)}>
                Use changed again
              </Button>
            )}
            <Button
              disabled={busy}
              title="A folder built with npm run frontend"
              onClick={() => void pickFolder().then((folder) => folder && load(folder))}
            >
              <FolderOpen size={14} /> Load…
            </Button>
          </>
        )}
      </SettingsRow>
    </SettingsSection>
  )
}

const newThemeId = () => `custom-${Math.random().toString(36).slice(2, 8)}`
const copyOf = (theme: ThemeDef): ThemeDef => ({ ...structuredClone(theme), id: newThemeId(), name: `${theme.name} copy`.slice(0, 48), custom: true, published: undefined, omarchy: undefined, background: undefined })

async function deleteTheme(theme: ThemeDef, remove: (id: string) => void) {
  const detail = theme.published
    ? 'Its file, and any background picture beside it, is deleted from the themes folder. You can’t undo this.'
    : 'You can’t undo this. If you exported it, you can add it again from its file.'
  if (!(await confirmDialog(detail, { title: `Delete the theme “${theme.name}”?`, okLabel: 'Delete', danger: true }))) return
  if (!theme.published) return remove(theme.id)
  try {
    await unpublishTheme(theme.id)
  } catch (err) {
    await showError(String((err as Error)?.message ?? err), 'Couldn’t delete the theme')
  }
}

async function revealTheme(dir: string, theme: ThemeDef) {
  try {
    await revealInFinder(publishedThemePath(dir, theme.id))
  } catch (err) {
    await showError(String((err as Error)?.message ?? err), 'Couldn’t show the theme’s file')
  }
}

/** Saves a theme as a .json file someone can add with Add theme, in Writan or T3 Code’s format. */
async function exportTheme(theme: ThemeDef) {
  const name = `${theme.name.replace(/[\\/:*?"<>|]+/g, '').trim() || 'theme'}.json`
  try {
    await saveBytesAs(name, new TextEncoder().encode(`${JSON.stringify(themeFile(theme), null, 2)}\n`))
  } catch (err) {
    await showError(String((err as Error)?.message ?? err), 'Couldn’t export the theme')
  }
}

/** A theme card's ⋯ menu. */
function ThemeMenu({ name, items }: { name: string; items: MenuEntry[] }) {
  const [at, setAt] = useState<{ x: number; y: number; opener: HTMLElement } | null>(null)
  return (
    <>
      <IconButton
        label={`More for ${name}`}
        size="sm"
        active={!!at}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          setAt({ x: r.right, y: r.bottom + 4, opener: e.currentTarget })
        }}
      >
        <MoreHorizontal size={14} />
      </IconButton>
      {at && <PopoverMenu anchor={{ x: at.x, y: at.y, align: 'end' }} items={items} opener={at.opener} onClose={() => setAt(null)} />}
    </>
  )
}

/** Every shortcut, grouped; click one and press new keys to change it. Hotkeys' recorder reads the keys. */
function ShortcutsPage() {
  const custom = useShortcuts((s) => s.custom)
  const assign = useShortcuts((s) => s.assign)
  const [query, setQuery] = useState('')
  const [editing, setEditing] = useState<string | null>(null)
  const [note, setNote] = useState<{ id: string; text: string } | null>(null)
  const [hint, setHint] = useState<string | null>(null)
  const id = useRef(editing)
  id.current = editing
  const recorder = useHotkeyRecorder({
    platform: KEY_PLATFORM,
    validate: (keys, { event }) => {
      if (!isValidKeys(keys)) return `Include ${keyLabel('Mod')} in the shortcut, or use a function key.`
      const owner = id.current ? clashes(id.current, keys, undefined, event).find((s) => s.fixed) : undefined
      return owner ? `${keyLabel(keys)} is ${owner.label}, which can't change.` : true
    },
    onReject: (rejection) => setHint(rejection.message ?? "Those keys can't be a shortcut."),
    onRecord: (keys, { event }) => {
      if (!id.current) return
      const lost = assign(id.current, keys, event)
      setNote(lost.length ? { id: id.current, text: `Removed from ${lost.map((l) => l.label).join(', ')}.` } : null)
      setEditing(null)
    },
    onClear: () => {
      if (id.current) assign(id.current, '')
      setEditing(null)
    },
    onCancel: () => setEditing(null),
  })
  const { startRecording, stopRecording } = recorder

  useEffect(() => {
    if (!editing) return
    recording = true
    setHint(null)
    void syncMenu({ paused: true })
    startRecording()
    // Clicking elsewhere stops recording.
    const onDown = (e: MouseEvent) => !(e.target as HTMLElement).closest('.shortcut-keys.recording') && setEditing(null)
    window.addEventListener('mousedown', onDown, true)
    return () => {
      recording = false
      stopRecording()
      window.removeEventListener('mousedown', onDown, true)
      void syncMenu()
    }
  }, [editing, startRecording, stopRecording])

  const q = query.trim().toLowerCase()
  const shown = SHORTCUTS.filter((s) => !q || s.label.toLowerCase().includes(q) || s.group.toLowerCase().includes(q) || shortcutLabel(s.id, custom).toLowerCase().includes(q))
  const groups = [...new Set(shown.map((s) => s.group))]

  return (
    <>
      <div className="shortcut-tools">
        <TextField className="shortcut-search" icon={<Search size={13} className="faint" />} value={query} placeholder="Search shortcuts" onChange={(e) => setQuery(e.currentTarget.value)} />
        <span className="settings-hint">Click one and press new keys. {keyLabel('Backspace')} removes it.</span>
      </div>
      {groups.map((group) => (
        <SettingsSection key={group} title={group} className="shortcut-group">
          {shown
            .filter((s) => s.group === group)
            .map((s) => (
              <ShortcutRow
                key={s.id}
                def={s}
                keys={keysFor(s.id, custom)}
                changed={s.id in custom}
                editing={editing === s.id}
                note={note?.id === s.id ? note.text : editing === s.id ? hint : null}
                onEdit={(on) => {
                  setEditing(on ? s.id : null)
                  if (on) setNote(null)
                }}
                onReset={() => setNote(null)}
              />
            ))}
        </SettingsSection>
      ))}
      {!groups.length && <p className="settings-hint">No shortcuts match “{query}”.</p>}
    </>
  )
}

function ShortcutRow({
  def,
  keys,
  changed,
  editing,
  note,
  onEdit,
  onReset,
}: {
  def: ShortcutDef
  keys: string
  changed: boolean
  editing: boolean
  note: string | null
  onEdit: (on: boolean) => void
  onReset: () => void
}) {
  const reset = useShortcuts((s) => s.reset)
  const label = shortcutLabel(def.id)
  return (
    <div className="shortcut-row">
      <span className="shortcut-label">
        {def.label}
        {def.fixed && <span className="settings-hint"> (fixed)</span>}
        {note && <span className="shortcut-note">{note}</span>}
      </span>
      {changed && !editing && (
        <IconButton label="Use the default" size="sm" onClick={() => (reset(def.id), onReset())}>
          <RotateCcw size={13} />
        </IconButton>
      )}
      <button
        type="button"
        className={`shortcut-keys ${editing ? 'recording' : ''} ${keys ? '' : 'none'}`}
        disabled={def.fixed}
        aria-label={`${def.label}: ${keys ? label : 'no shortcut'}. Change`}
        onClick={() => onEdit(!editing)}
      >
        {editing ? 'Press keys…' : keys ? <Keys id={def.id} keys={keys} /> : 'None'}
      </button>
    </div>
  )
}

/** Keys as separate caps: ⇧ ⌘ N on a Mac, Ctrl Shift N elsewhere. */
function Keys({ id, keys }: { id: string; keys: string }) {
  const caps = keyCaps(keys)
  const through = SHORTCUTS.find((s) => s.id === id)?.through
  if (through) caps[caps.length - 1] += `–${through}`
  return (
    <>
      {caps.map((c, i) => (
        <kbd key={i}>{c}</kbd>
      ))}
    </>
  )
}
