// Settings on a phone or tablet: a page that slides up over the app, with only what applies
// there. The desktop's dialog (components/Settings.tsx) also covers AI, shortcuts, plugins,
// updates and default apps, none of which a phone has. Both use the same stores.
import { Check, ChevronDown, ChevronLeft, ChevronRight, Download, ExternalLink, Monitor, Moon, Plus, Sun, Trash2, User, X } from 'lucide-react'
import type { ReactNode } from 'react'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'
import './mobile-settings.css'
import { displayName, setDisplayName } from '../collab/session'
import { AddTheme } from '../components/AddTheme'
import { Spinner } from '../components/ui'
import { formatBytes, OCR_PACK_CATALOG } from '../lib/ocr/catalog'
import { useOcrPacks } from '../lib/ocr/packs'
import { confirmDialog, openExternal } from '../lib/platform'
import type { Appearance, ThemeDef } from '../lib/themes'
import { orbBackground } from '../lib/themes'
import { analyticsShownOn, setAnalytics, useAnalytics } from '../state/analytics'
import { allThemes, useAppearance } from '../state/appearance'
import { useSettings } from '../state/settings'
import { useSetup } from '../state/setup'
import { useWorkspace } from '../state/workspace'

const LicensesPage = lazy(() => import('../components/Licenses'))

const PRIVACY_URL = 'https://github.com/elijahroizman/writan/blob/main/PRIVACY.md'

const DELAYS = [1, 3, 10, 30]

/** How long the page takes to slide away (mobile-settings.css). */
const LEAVE_MS = 220

export default function MobileSettings() {
  const setOpen = useSettings((s) => s.setOpen)
  const page = useSettings((s) => s.page)
  const setPage = useSettings((s) => s.setPage)
  const [leaving, setLeaving] = useState(false)
  const [scrolled, setScrolled] = useState(false)
  const licenses = page === 'licenses'

  const close = () => {
    if (leaving) return
    setLeaving(true)
    const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    window.setTimeout(() => setOpen(false), still ? 0 : LEAVE_MS)
  }
  const closeRef = useRef(close)
  closeRef.current = close

  // A keyboard on a tablet: esc goes back from the licenses, then closes.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || document.querySelector('.add-theme, .menu-backdrop')) return
      e.stopPropagation()
      if (useSettings.getState().page === 'licenses') useSettings.getState().setPage('general')
      else closeRef.current()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])

  return (
    <div className="ms" role="dialog" aria-modal="true" aria-labelledby="ms-title" data-leaving={leaving || undefined}>
      <header className="ms-header" data-scrolled={scrolled || undefined}>
        {licenses ? (
          <button type="button" className="ms-back" onClick={() => setPage('general')}>
            <ChevronLeft size={22} strokeWidth={2.25} />
            Settings
          </button>
        ) : (
          <h1 id="ms-title">Settings</h1>
        )}
        {licenses && (
          <h1 id="ms-title" className="ms-subtitle">
            Licenses
          </h1>
        )}
        <button type="button" className="ms-done" onClick={close}>
          Done
        </button>
      </header>
      <div className="ms-scroll" key={licenses ? 'licenses' : 'main'} onScroll={(e) => setScrolled(e.currentTarget.scrollTop > 4)}>
        {licenses ? (
          <div className="ms-licenses">
            <Suspense fallback={<Spinner />}>
              <LicensesPage />
            </Suspense>
          </div>
        ) : (
          <>
            <YouSection />
            <AppearanceSection />
            <DocumentsSection />
            <OcrSection />
            <PrivacySection />
            <AboutSection onWelcome={() => (setOpen(false), useSetup.getState().show())} onLicenses={() => setPage('licenses')} />
          </>
        )}
      </div>
    </div>
  )
}

function Section({ label, note, children }: { label: string; note?: ReactNode; children: ReactNode }) {
  return (
    <section className="ms-section" aria-label={label}>
      <h2 className="ms-label">{label}</h2>
      {children}
      {note && <p className="ms-note">{note}</p>}
    </section>
  )
}

/** A switch the size of a row, as tapping anywhere on the row flips it. */
function SwitchRow({ label, checked, onChange }: { label: string; checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <label className="ms-row">
      <span className="ms-row-label">{label}</span>
      <input type="checkbox" role="switch" className="ms-switch" checked={checked} onChange={(e) => onChange(e.currentTarget.checked)} />
    </label>
  )
}

function Segments<T extends string | number>({ label, value, options, onChange }: { label: string; value: T; options: { value: T; label: string; icon?: ReactNode }[]; onChange: (v: T) => void }) {
  return (
    <div className="ms-segments" role="radiogroup" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" role="radio" aria-checked={value === o.value} onClick={() => onChange(o.value)}>
          {o.icon}
          {o.label}
        </button>
      ))}
    </div>
  )
}

function YouSection() {
  const [name, setName] = useState(displayName)
  const initial = name.trim().charAt(0).toUpperCase()
  return (
    <Section label="You" note="People see your name when you edit a document together.">
      <label className="ms-card ms-you">
        <span className="ms-avatar" aria-hidden="true">
          {initial || <User size={22} />}
        </span>
        <input
          value={name}
          placeholder="Your name"
          autoComplete="name"
          enterKeyHint="done"
          aria-label="Your name"
          onChange={(e) => {
            setName(e.currentTarget.value)
            setDisplayName(e.currentTarget.value)
          }}
          onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        />
      </label>
    </Section>
  )
}

function AppearanceSection() {
  const mode = useWorkspace((s) => s.themeMode)
  const setThemeMode = useWorkspace((s) => s.setThemeMode)
  const light = useAppearance((s) => s.light)
  const dark = useAppearance((s) => s.dark)
  const custom = useAppearance((s) => s.custom)
  const published = useAppearance((s) => s.published)
  const { use, remove } = useAppearance.getState()
  const [adding, setAdding] = useState(false)
  const themes = allThemes(custom, published)

  const removeTheme = async (t: ThemeDef) => {
    if (await confirmDialog('You can add it again from its file if you exported it.', { title: `Delete the theme “${t.name}”?`, okLabel: 'Delete', danger: true })) remove(t.id)
  }

  return (
    <Section label="Appearance" note="Tap a sun or a moon to use a theme in light or dark mode only. Tap its name to use it for both.">
      <Segments
        label="Light and dark"
        value={mode}
        onChange={setThemeMode}
        options={[
          { value: 'system', label: 'System', icon: <Monitor size={16} /> },
          { value: 'light', label: 'Light', icon: <Sun size={16} /> },
          { value: 'dark', label: 'Dark', icon: <Moon size={16} /> },
        ]}
      />
      <div className="ms-themes">
        {themes.map((t) => (
          <div key={t.id} className="ms-card ms-theme" data-on={light === t.id || dark === t.id || undefined}>
            <div className="ms-orbs">
              <Orb theme={t} mode="light" selected={light === t.id} onSelect={() => use(t.id, 'light')} />
              <Orb theme={t} mode="dark" selected={dark === t.id} onSelect={() => use(t.id, 'dark')} />
            </div>
            <div className="ms-theme-foot">
              <button type="button" className="ms-theme-name" aria-label={`Use ${t.name} for light and dark`} onClick={() => use(t.id)}>
                {t.name}
              </button>
              {t.custom && !t.published && (
                <button type="button" className="ms-icon" aria-label={`Delete ${t.name}`} onClick={() => void removeTheme(t)}>
                  <Trash2 size={16} />
                </button>
              )}
            </div>
          </div>
        ))}
        <button type="button" className="ms-card ms-theme ms-add-theme" onClick={() => setAdding(true)}>
          <Plus size={18} />
          Add theme
        </button>
      </div>
      {adding && <AddTheme onClose={() => setAdding(false)} />}
    </Section>
  )
}

/** How a theme looks in light or in dark. Tap to use it for just that appearance. */
function Orb({ theme, mode, selected, onSelect }: { theme: ThemeDef; mode: Appearance; selected: boolean; onSelect: () => void }) {
  return (
    <button type="button" className="ms-orb" aria-label={`${theme.name}: use in ${mode} mode`} aria-pressed={selected} onClick={onSelect}>
      <span className="ms-orb-ball" style={{ background: orbBackground(theme, mode) }} />
      <span className="ms-orb-badge">{mode === 'light' ? <Sun size={12} strokeWidth={2.25} /> : <Moon size={12} strokeWidth={2.25} />}</span>
    </button>
  )
}

function DocumentsSection() {
  const autosave = useSettings((s) => s.autosave)
  const setAutosave = useSettings((s) => s.setAutosave)
  const history = useSettings((s) => s.history)
  const setHistory = useSettings((s) => s.setHistory)
  return (
    <Section label="Documents" note="Version history keeps a copy each time a file is saved, so you can go back to an earlier version. Copies stay on this device.">
      <div className="ms-card">
        <SwitchRow label="Save automatically" checked={autosave.enabled} onChange={(enabled) => setAutosave({ enabled })} />
        {autosave.enabled && (
          <div className="ms-row ms-row-stack">
            <span className="ms-row-label">Save after you stop editing for</span>
            <Segments label="Save after you stop editing for" value={autosave.delay} onChange={(delay) => setAutosave({ delay })} options={DELAYS.map((d) => ({ value: d, label: `${d} sec` }))} />
          </div>
        )}
        <SwitchRow label="Version history" checked={history} onChange={setHistory} />
      </div>
    </Section>
  )
}

/** The languages Writan reads scanned pages in. The same packs as the desktop's (lib/ocr/packs.ts). */
function OcrSection() {
  const { selectedLangs, setSelectedLangs, installed, totalBytes, progress, refreshPacks, downloadPack, cancelDownload, removePack } = useOcrPacks()
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [removing, setRemoving] = useState<Record<string, boolean>>({})
  const [all, setAll] = useState(false)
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
    <Section
      label="Text in scanned PDFs"
      note={
        <>
          Writan reads scanned pages on this device, so you can find, select and copy their text. Choose the languages your scans are in.
          {totalBytes > 0 && ` ${formatBytes(totalBytes)} downloaded.`}
        </>
      }
    >
      {errors.inventory && (
        <p className="ms-error" role="alert">
          {errors.inventory}
        </p>
      )}
      <div className="ms-card" data-testid="settings-ocr-packs">
        {OCR_PACK_CATALOG.map((pack) => {
          const selected = selectedLangs.includes(pack.code)
          const cached = installed.find((entry) => entry.code === pack.code)
          const download = progress[pack.code]
          // Until More languages, the list is the main ones and any chosen or downloaded.
          if (!all && !pack.primary && !selected && !cached && !download) return null
          const action = download ? 'cancel' : cached?.sha256Verified ? 'remove' : 'download'
          const only = selected && selectedLangs.length === 1
          return (
            <div key={pack.code} className="ms-row ms-lang">
              <button
                type="button"
                role="checkbox"
                className="ms-lang-pick"
                aria-checked={selected}
                aria-disabled={only || undefined}
                onClick={() => {
                  if (only) return
                  setSelectedLangs(selected ? selectedLangs.filter((code) => code !== pack.code) : [...selectedLangs, pack.code])
                  // A chosen language downloads right away, so scans can use it offline.
                  if (!selected && action === 'download') void updatePack(pack.code, 'download')
                }}
              >
                <span className="ms-check">{selected && <Check size={14} strokeWidth={3} />}</span>
                <span className="ms-lang-text">
                  <span className="ms-row-label">{pack.name}</span>
                  <span className="ms-row-sub">
                    {pack.nativeName !== pack.name && (
                      <>
                        <bdi>{pack.nativeName}</bdi> ·{' '}
                      </>
                    )}
                    {cached?.builtIn ? 'Built in' : download ? `${formatBytes(download.received)} of ${formatBytes(download.total)}` : cached?.sha256Verified ? `${formatBytes(pack.size)} · Downloaded` : formatBytes(pack.size)}
                  </span>
                  {download && <progress className="ms-progress" aria-label={`Downloading ${pack.name}`} value={download.received} max={download.total} />}
                  {errors[pack.code] && (
                    <span className="ms-error" role="alert">
                      {errors[pack.code]}
                    </span>
                  )}
                </span>
              </button>
              {!cached?.builtIn && (
                <button
                  type="button"
                  className="ms-pack-btn"
                  data-action={action}
                  aria-label={`${action === 'download' ? 'Download' : action === 'cancel' ? 'Cancel' : 'Remove'} ${pack.name}`}
                  disabled={removing[pack.code]}
                  onClick={() => void updatePack(pack.code, action)}
                >
                  {action === 'download' ? <Download size={18} /> : action === 'cancel' ? <X size={18} /> : <Trash2 size={17} />}
                </button>
              )}
            </div>
          )
        })}
        <button type="button" className="ms-row ms-link ms-more" aria-expanded={all} onClick={() => setAll(!all)}>
          <span className="ms-row-label">{all ? 'Fewer languages' : 'More languages'}</span>
          <ChevronDown size={18} className="ms-chevron" />
        </button>
      </div>
    </Section>
  )
}

function PrivacySection() {
  const choice = useAnalytics((s) => s.choice)
  return (
    <Section label="Privacy" note="File types, features used and how fast documents open. Never your documents, their names or anything in them.">
      <div className="ms-card">
        <SwitchRow label="Send anonymous usage data" checked={analyticsShownOn(choice)} onChange={setAnalytics} />
        <button type="button" className="ms-row ms-link" onClick={() => void openExternal(PRIVACY_URL)}>
          <span className="ms-row-label">What Writan collects</span>
          <ExternalLink size={17} className="ms-chevron" />
        </button>
      </div>
    </Section>
  )
}

function AboutSection({ onWelcome, onLicenses }: { onWelcome: () => void; onLicenses: () => void }) {
  return (
    <Section label="About">
      <div className="ms-card">
        <div className="ms-row">
          <span className="ms-row-label">Version</span>
          <span className="ms-row-value">{__APP_VERSION__}</span>
        </div>
        <button type="button" className="ms-row ms-link" onClick={onLicenses}>
          <span className="ms-row-label">Open-source licenses</span>
          <ChevronRight size={18} className="ms-chevron" />
        </button>
        <button type="button" className="ms-row ms-link" onClick={onWelcome}>
          <span className="ms-row-label">Show the welcome again</span>
          <ChevronRight size={18} className="ms-chevron" />
        </button>
      </div>
    </Section>
  )
}
