// Settings on a phone or tablet, built the way iOS builds its own: a large title over short
// grouped lists, where each row pushes a page that slides in from the right, with a back button
// and a swipe from the left edge to go back. Only what applies on a phone is here; the desktop's
// dialog (components/Settings.tsx) also covers AI, shortcuts, plugins, updates and default apps.
// Both use the same stores.
import { Check, ChevronLeft, ChevronDown, Download, ExternalLink, FileText, Hand, Info, Palette, Pencil, ScanText, Trash2, User, X } from 'lucide-react'
import type { ReactNode } from 'react'
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import './mobile-settings.css'
import { displayName, setDisplayName } from '../collab/session'
import { Spinner } from '../components/ui'
import { formatBytes, OCR_PACK_CATALOG } from '../lib/ocr/catalog'
import { useOcrPacks } from '../lib/ocr/packs'
import { openExternal } from '../lib/platform'
import { analyticsShownOn, setAnalytics, useAnalytics } from '../state/analytics'
import type { SettingsPage } from '../state/settings'
import { useSettings } from '../state/settings'
import { useSetup } from '../state/setup'
import { useWorkspace } from '../state/workspace'
import { AddThemePage, AppearancePage, modeLabel, ThemePickerPage, useHasDeletableThemes } from './MobileAppearance'
import type { PageId } from './SettingsList'
import { ActionRow, CheckRow, Group, NavContext, NavRow, PAGE_TITLES, SwitchRow, Tile, ValueRow, useNav } from './SettingsList'

const LicensesPage = lazy(() => import('../components/Licenses'))

const PRIVACY_URL = 'https://github.com/elijahroizman/writan/blob/main/PRIVACY.md'

const DELAYS = [1, 3, 10, 30]

/** How long Settings takes to slide away, and a page to slide in or out (mobile-settings.css). */
const LEAVE_MS = 220
const PUSH_MS = 420

const still = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches

function useLandscape() {
  const [landscape, setLandscape] = useState(() => window.matchMedia('(orientation: landscape)').matches)
  useEffect(() => {
    const mq = window.matchMedia('(orientation: landscape)')
    const onChange = () => setLandscape(mq.matches)
    mq.addEventListener('change', onChange)
    return () => mq.removeEventListener('change', onChange)
  }, [])
  return landscape
}

interface Entry {
  page: PageId
  key: number
  /** Slides in when it's shown: false for the pages Settings opens on. */
  enter: boolean
}

let nextKey = 0
const entry = (page: PageId, enter: boolean): Entry => ({ page, key: nextKey++, enter })

/** The pages Settings opens on, for a page asked for by the rest of the app. */
function opening(page: SettingsPage): Entry[] {
  const root = entry('root', false)
  if (page === 'licenses') return [root, entry('about', false), entry('licenses', false)]
  if (page === 'appearance') return [root, entry('appearance', false)]
  return [root]
}

export default function MobileSettings() {
  const setOpen = useSettings((s) => s.setOpen)
  const [closing, setClosing] = useState(false)
  const [stack, setStack] = useState(() => opening(useSettings.getState().page))
  const [leaving, setLeaving] = useState<Entry | null>(null)
  const stackRef = useRef(stack)
  stackRef.current = stack
  const ref = useRef<HTMLDivElement>(null)

  const close = () => {
    if (closing) return
    setClosing(true)
    window.setTimeout(() => setOpen(false), still() ? 0 : LEAVE_MS)
  }
  const closeRef = useRef(close)
  closeRef.current = close

  const push = useCallback((page: PageId) => {
    setStack((s) => (s[s.length - 1].page === page ? s : [...s, entry(page, !still())]))
  }, [])

  /** Back a page. `instant` when a swipe has already moved it off the screen. */
  const pop = useCallback((instant = false) => {
    const s = stackRef.current
    if (s.length < 2) return
    const top = s[s.length - 1]
    stackRef.current = s.slice(0, -1)
    setStack(stackRef.current)
    if (instant || still()) return
    setLeaving(top)
    window.setTimeout(() => setLeaving((l) => (l === top ? null : l)), PUSH_MS)
  }, [])

  // A keyboard on a tablet: esc goes back a page, then closes.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || document.querySelector('.menu-backdrop, .modal-backdrop')) return
      e.stopPropagation()
      if (stackRef.current.length > 1) pop()
      else closeRef.current()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [pop])

  // A swipe from the left edge drags the page away, as on iOS, and lets go past 40% (or flicked).
  useEffect(() => {
    const el = ref.current
    if (!el) return
    type Drag = { x: number; y: number; on: boolean; top: HTMLElement; under: HTMLElement; w: number; dx: number; at: number; speed: number }
    let drag: Drag | null = null
    const paint = (d: Drag, dx: number) => {
      d.top.style.transform = `translateX(${dx}px)`
      d.under.style.transform = `translateX(${(dx - d.w) * 0.3}px)`
      d.under.style.setProperty('--ms-dim', String(1 - dx / d.w))
    }
    const start = (e: TouchEvent) => {
      const t = e.touches[0]
      if (stackRef.current.length < 2 || e.touches.length !== 1 || t.clientX > 24) return
      const top = el.querySelector<HTMLElement>('.ms-page[data-state="top"]')
      const under = el.querySelector<HTMLElement>('.ms-page[data-state="under"]')
      if (top && under) drag = { x: t.clientX, y: t.clientY, on: false, top, under, w: el.clientWidth, dx: 0, at: e.timeStamp, speed: 0 }
    }
    const move = (e: TouchEvent) => {
      if (!drag) return
      const t = e.touches[0]
      const dx = t.clientX - drag.x
      const dy = t.clientY - drag.y
      if (!drag.on) {
        if (Math.abs(dy) > 10 && Math.abs(dy) > Math.abs(dx)) {
          drag = null
          return
        }
        if (dx < 8) return
        drag.on = true
        drag.top.style.transition = drag.under.style.transition = 'none'
      }
      e.preventDefault()
      const next = Math.max(0, dx)
      drag.speed = (next - drag.dx) / Math.max(1, e.timeStamp - drag.at)
      drag.at = e.timeStamp
      drag.dx = next
      paint(drag, next)
    }
    const end = () => {
      const d = drag
      drag = null
      if (!d?.on) return
      const go = d.dx > d.w * 0.4 || (d.speed > 0.35 && d.dx > 24)
      const ms = go ? Math.max(120, Math.min(300, (d.w - d.dx) / Math.max(1, d.speed))) : 260
      d.top.style.transition = d.under.style.transition = `transform ${ms}ms cubic-bezier(0.2, 0.8, 0.2, 1)`
      paint(d, go ? d.w : 0)
      window.setTimeout(() => {
        if (go) flushSync(() => pop(true))
        for (const p of [d.top, d.under]) {
          p.style.transition = ''
          p.style.transform = ''
          p.style.removeProperty('--ms-dim')
        }
      }, ms)
    }
    el.addEventListener('touchstart', start, { passive: true })
    el.addEventListener('touchmove', move, { passive: false })
    el.addEventListener('touchend', end)
    el.addEventListener('touchcancel', end)
    return () => {
      el.removeEventListener('touchstart', start)
      el.removeEventListener('touchmove', move)
      el.removeEventListener('touchend', end)
      el.removeEventListener('touchcancel', end)
    }
  }, [pop])

  const shown = leaving ? [...stack, leaving] : stack
  return (
    <NavContext.Provider value={{ push, pop: () => pop() }}>
      <div ref={ref} className="ms" role="dialog" aria-modal="true" aria-labelledby="ms-title" data-leaving={closing || undefined}>
        {shown.map((e, i) => {
          const state = e === leaving ? 'leaving' : i === stack.length - 1 ? 'top' : i === stack.length - 2 ? 'under' : 'hidden'
          const before = i > 0 ? shown[i - 1].page : null
          return <PageView key={e.key} entry={e} state={state} back={before && PAGE_TITLES[before]} onDone={close} onClose={() => setOpen(false)} />
        })}
      </div>
    </NavContext.Provider>
  )
}


type PageState = 'top' | 'under' | 'hidden' | 'leaving'

function PageView({ entry, state, back, onDone, onClose }: { entry: Entry; state: PageState; back: string | null; onDone: () => void; onClose: () => void }) {
  const { pop } = useNav()
  const landscape = useLandscape()
  const [editing, setEditing] = useState(false)
  const deletable = useHasDeletableThemes()
  const page = entry.page
  let right: ReactNode = null
  let body: ReactNode
  switch (page) {
    case 'root':
      right = (
        <button type="button" className="ms-bar-btn ms-bar-strong" onClick={onDone}>
          Done
        </button>
      )
      body = <RootPage />
      break
    case 'appearance':
      if (deletable || editing)
        right = (
          <button type="button" className={`ms-bar-btn${editing ? ' ms-bar-strong' : ''}`} onClick={() => setEditing(!editing)}>
            {editing ? 'Done' : 'Edit'}
          </button>
        )
      body = <AppearancePage editing={editing && deletable} setEditing={setEditing} />
      break
    case 'theme-light':
    case 'theme-dark':
      body = <ThemePickerPage mode={page === 'theme-light' ? 'light' : 'dark'} />
      break
    case 'add-theme':
      body = <AddThemePage />
      break
    case 'documents':
      body = <DocumentsPage />
      break
    case 'ocr':
      body = <OcrPage />
      break
    case 'privacy':
      body = <PrivacyPage />
      break
    case 'about':
      body = <AboutPage onWelcome={() => (onClose(), useSetup.getState().show())} />
      break
    case 'licenses':
      body = (
        <div className="ms-licenses">
          <Suspense fallback={<Spinner />}>
            <LicensesPage />
          </Suspense>
        </div>
      )
      break
  }
  return (
    <Screen page={page} state={state} enter={entry.enter} title={PAGE_TITLES[page]} large={page === 'root' && !landscape} back={back} onBack={pop} right={right}>
      {body}
    </Screen>
  )
}

/**
 * One page: a bar with the back button, the title and an action, over a list that scrolls under
 * it. The root page's title is large and moves into the bar as the list scrolls up.
 */
function Screen({ page, state, enter, title, large, back, onBack, right, children }: { page: PageId; state: PageState; enter: boolean; title: string; large: boolean; back: string | null; onBack: () => void; right: ReactNode; children: ReactNode }) {
  const [scrolled, setScrolled] = useState(false)
  const [collapsed, setCollapsed] = useState(!large)
  useEffect(() => {
    setCollapsed(!large)
  }, [large])
  const top = state === 'top'
  // The title is always centred, as iOS centres it. When the back button's name doesn't fit beside
  // it, the button says Back, as iOS's does, and only when that doesn't fit either keeps only its
  // chevron, rather than pushing the title aside.
  const inner = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const el = inner.current
    if (!el || !back) return
    const fit = () => {
      el.removeAttribute('data-bare-back')
      el.removeAttribute('data-short-back')
      const label = el.querySelector<HTMLElement>('.ms-back-full')
      if (!label || label.scrollWidth <= label.clientWidth + 1) return
      el.setAttribute('data-short-back', '')
      const short = el.querySelector<HTMLElement>('.ms-back-short')
      if (short && short.scrollWidth > short.clientWidth + 1) el.setAttribute('data-bare-back', '')
    }
    fit()
    const watch = new ResizeObserver(fit)
    watch.observe(el)
    return () => watch.disconnect()
  }, [back, title])
  return (
    <section className="ms-page" data-page={page} data-state={state} data-enter={enter || undefined} aria-hidden={!top || undefined} inert={!top}>
      <header className="ms-bar" data-scrolled={scrolled || undefined} data-collapsed={collapsed || undefined}>
        <div className="ms-bar-inner" ref={inner}>
          <div className="ms-bar-side">
            {back && (
              <button type="button" className="ms-bar-btn ms-back" aria-label={back} onClick={onBack}>
                <ChevronLeft size={28} strokeWidth={2.25} aria-hidden="true" />
                <span className="ms-back-full">{back}</span>
                <span className="ms-back-short">Back</span>
              </button>
            )}
          </div>
          <h2 className="ms-bar-title" id={large ? undefined : top ? 'ms-title' : undefined} aria-hidden={large || undefined}>
            {title}
          </h2>
          <div className="ms-bar-side ms-bar-right">{right}</div>
        </div>
      </header>
      <div
        className="ms-scroll"
        onScroll={(e) => {
          const y = e.currentTarget.scrollTop
          setScrolled(y > 2)
          if (large) setCollapsed(y > 38)
        }}
      >
        {large && (
          <h1 className="ms-large" id={top ? 'ms-title' : undefined}>
            {title}
          </h1>
        )}
        <div className="ms-content">{children}</div>
      </div>
    </section>
  )
}

const TILE = { blue: '#0a84ff', orange: '#ff9f0a', green: '#30d158', indigo: '#5e5ce6', grey: '#8e8e93' }

function RootPage() {
  const { push } = useNav()
  const mode = useWorkspace((s) => s.themeMode)
  const langs = useOcrPacks((s) => s.selectedLangs)
  const names = OCR_PACK_CATALOG.filter((p) => langs.includes(p.code)).map((p) => p.name)
  return (
    <>
      <Profile />
      <Group>
        <NavRow icon={<Tile color={TILE.blue}><Palette size={18} /></Tile>} label="Appearance" value={modeLabel(mode)} onClick={() => push('appearance')} />
        <NavRow icon={<Tile color={TILE.orange}><FileText size={18} /></Tile>} label="Documents" onClick={() => push('documents')} />
        <NavRow
          icon={<Tile color={TILE.green}><ScanText size={18} /></Tile>}
          label="Text in scanned PDFs"
          value={names.length > 1 ? `${names.length} languages` : names[0]}
          onClick={() => push('ocr')}
        />
      </Group>
      <Group>
        <NavRow icon={<Tile color={TILE.indigo}><Hand size={18} /></Tile>} label="Privacy" onClick={() => push('privacy')} />
        <NavRow icon={<Tile color={TILE.grey}><Info size={18} /></Tile>} label="About" onClick={() => push('about')} />
      </Group>
    </>
  )
}

/** Your name, which people see when you edit together, like the account at the top of iOS Settings. */
function Profile() {
  const [name, setName] = useState(displayName)
  const initial = name.trim().charAt(0).toUpperCase()
  return (
    <Group label="You">
      <label className="ms-row ms-profile">
        <span className="ms-avatar" aria-hidden="true">
          {initial || <User size={26} />}
        </span>
        <span className="ms-row-text">
          <span className="ms-profile-field">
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
            <Pencil size={15} className="ms-profile-edit" aria-hidden="true" />
          </span>
          <span className="ms-row-sub">Shown to people you edit with</span>
        </span>
      </label>
    </Group>
  )
}

function DocumentsPage() {
  const autosave = useSettings((s) => s.autosave)
  const setAutosave = useSettings((s) => s.setAutosave)
  const history = useSettings((s) => s.history)
  const setHistory = useSettings((s) => s.setHistory)
  return (
    <>
      <div className="ms-col-group">
        <Group footer={autosave.enabled ? undefined : 'Files save only when you tap Save.'}>
          <SwitchRow label="Save automatically" checked={autosave.enabled} onChange={(enabled) => setAutosave({ enabled })} />
        </Group>
        {autosave.enabled && (
          <Group header="Save after you stop editing for">
            {DELAYS.map((d) => (
              <CheckRow key={d} label={d === 1 ? '1 second' : `${d} seconds`} checked={autosave.delay === d} onClick={() => setAutosave({ delay: d })} />
            ))}
          </Group>
        )}
      </div>
      <div className="ms-col-group">
        <Group footer="Version history keeps a copy each time a file is saved, so you can go back to an earlier version. Copies stay on this device.">
          <SwitchRow label="Version history" checked={history} onChange={setHistory} />
        </Group>
      </div>
    </>
  )
}

/** The OCR packs for the phone's own languages (navigator.languages), English always first. */
const PHONE_LANGS: Record<string, string> = { he: 'heb', iw: 'heb', ar: 'ara', fr: 'fra', de: 'deu', es: 'spa', it: 'ita', pt: 'por', ru: 'rus', ja: 'jpn', ko: 'kor' }
function phonePacks(): string[] {
  const codes = ['eng']
  for (const tag of navigator.languages ?? [navigator.language]) {
    const lower = tag.toLowerCase()
    // Only Simplified Chinese has a pack.
    const code = lower === 'zh' || /^zh-(cn|sg|hans)/.test(lower) ? 'chi_sim' : PHONE_LANGS[lower.split('-')[0]]
    if (code && !codes.includes(code)) codes.push(code)
  }
  return codes
}

/** The languages Writan reads scanned pages in. The same packs as the desktop's (lib/ocr/packs.ts). */
function OcrPage() {
  const { selectedLangs, setSelectedLangs, installed, totalBytes, progress, refreshPacks, downloadPack, cancelDownload, removePack } = useOcrPacks()
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [removing, setRemoving] = useState<Record<string, boolean>>({})
  const [all, setAll] = useState(false)
  const [phone] = useState(phonePacks)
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
    <>
      {errors.inventory && (
        <p className="ms-group-foot ms-foot-alone ms-error" role="alert">
          {errors.inventory}
        </p>
      )}
      <Group
        header="Languages"
        footer={`Writan reads scanned pages on this device, so you can find, select and copy their text. Choose the languages your scans are in.${totalBytes > 0 ? ` ${formatBytes(totalBytes)} downloaded.` : ''}`}
      >
        <div data-testid="settings-ocr-packs" className="ms-rows">
          {OCR_PACK_CATALOG.map((pack) => {
            const selected = selectedLangs.includes(pack.code)
            const cached = installed.find((entry) => entry.code === pack.code)
            const download = progress[pack.code]
            // Until More languages, the list is English, the phone's languages, and any chosen or downloaded.
            if (!all && !phone.includes(pack.code) && !selected && !cached && !download) return null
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
                  <span className="ms-row-text">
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
                  <span className="ms-checkmark" aria-hidden="true">
                    {selected && <Check size={20} strokeWidth={2.75} />}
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
        </div>
        <ActionRow label={all ? 'Fewer languages' : 'More languages'} trailing={<ChevronDown size={18} className="ms-more-chevron" data-open={all || undefined} aria-hidden="true" />} onClick={() => setAll(!all)} />
      </Group>
    </>
  )
}

function PrivacyPage() {
  const choice = useAnalytics((s) => s.choice)
  return (
    <>
      <Group footer="File types, features used and how fast documents open. Never your documents, their names or anything in them.">
        <SwitchRow label="Send anonymous usage data" checked={analyticsShownOn(choice)} onChange={setAnalytics} />
      </Group>
      <Group>
        <ActionRow label="What Writan collects" trailing={<ExternalLink size={17} className="ms-chevron" aria-hidden="true" />} onClick={() => void openExternal(PRIVACY_URL)} />
      </Group>
    </>
  )
}

function AboutPage({ onWelcome }: { onWelcome: () => void }) {
  const { push } = useNav()
  return (
    <>
      <Group>
        <ValueRow label="Version" value={__APP_VERSION__} />
      </Group>
      <Group>
        <NavRow label="Open-source licenses" onClick={() => push('licenses')} />
        <ActionRow label="Show the welcome again" onClick={onWelcome} />
      </Group>
    </>
  )
}
