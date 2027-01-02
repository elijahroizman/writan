// The update button's panel: the newest release's notes, or every one this copy missed, and the
// button that checks again or installs. It loads the first time the panel opens (UpdateButton.tsx).

import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { ArrowUpRight, Check } from 'lucide-react'
import { hasOpenModal } from '../lib/editorFocus'
import { isLinux, isMac, openExternal } from '../lib/platform'
import { checkForUpdates, packageManager, RELEASES_PAGE } from '../lib/updater'
import { displayVersion, isNightlyVersion, newer } from '../lib/versions'
import { closeUpdatePanel, updatesInstallable, useUpdate, type LinuxPackage, type ReleaseEntry, type UpdatePhase } from '../state/update'
import { useUpdateChannel, type UpdateChannel } from '../state/updateChannel'
import { runCommand } from '../App'
import { buttonLabel } from './UpdateButton'
import { Button, Spinner } from './ui'

/** The check finished and found nothing newer than this copy. */
const onLatest = (phase: UpdatePhase, version: string | null) => phase === 'current' && !(version && newer(version, __APP_VERSION__))

function heading(phase: UpdatePhase, version: string | null): string {
  if (phase === 'error' && !version) return 'Couldn’t check for updates'
  if (phase === 'checking' && !version) return 'Checking for updates'
  if (onLatest(phase, version)) return `Writan ${displayVersion(__APP_VERSION__)}`
  return version ? `Writan ${displayVersion(version)}` : 'Updates'
}

function detail(phase: UpdatePhase, error: string | null, publishedAt: string | null, version: string | null, linux: LinuxPackage | null, channel: UpdateChannel): string {
  const manager = packageManager(linux?.format ?? null)
  const date = formatDate(publishedAt)
  if (phase === 'error') return error ?? 'Couldn’t check for updates.'
  if (phase === 'checking') return 'Looking at the latest GitHub release'
  if (phase === 'downloading') return 'Downloading the update'
  if (phase === 'installing') return isMac ? 'Writan will quit and reopen' : isLinux ? `Installing with ${manager}, then Writan reopens` : 'The installer will restart Writan'
  if (phase === 'ready' && error) return error
  if (phase === 'ready' && isLinux) return `Installs with ${manager} after asking for your password`
  if (phase === 'ready') return date ? `Ready to install · ${date}` : 'Ready to install'
  if (isLinux && version && newer(version, __APP_VERSION__)) {
    const shown = displayVersion(version)
    return linux?.format && !isNightlyVersion(version)
      ? `Writan ${shown} is out. Install the new .${linux.format === 'pacman' ? 'pkg.tar.zst' : linux.format} from GitHub, and later versions come through ${manager}.`
      : `Writan ${shown} is out. Download it from GitHub.`
  }
  // The releases list can name a newer version before the update feed offers it: the feed moves
  // to a release a minute or so after it is public. Nothing installs yet, so it isn't "newest".
  if (updatesInstallable && phase === 'current' && version && newer(version, __APP_VERSION__)) return "It isn't ready to install yet. Check again in a few minutes."
  // Only a newer version installs, so a nightly stays put until a stable release passes it.
  if (channel === 'stable' && isNightlyVersion(__APP_VERSION__)) {
    return 'This copy is a nightly. Writan moves to stable at the next stable release newer than it.'
  }
  if (onLatest(phase, version)) return 'You’re on the latest version'
  if (!updatesInstallable) return date ? `Latest GitHub release · ${date}` : 'Latest GitHub release'
  return date ? `This is the newest release · ${date}` : 'This is the newest release'
}

function formatDate(iso: string | null): string | null {
  if (!iso) return null
  const date = new Date(iso)
  if (Number.isNaN(date.getTime())) return null
  return date.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })
}

let cachedMd: { render(src: string): string } | null = null
let cachedSanitize: ((html: string) => string) | null = null
/** Notes already rendered, so the panel opens again with them in place. */
const rendered = new Map<string, string>()
async function renderNotes(markdown: string): Promise<string> {
  const done = rendered.get(markdown)
  if (done !== undefined) return done
  if (!cachedMd || !cachedSanitize) {
    const [{ default: MarkdownIt }, { default: DOMPurify }] = await Promise.all([import('markdown-it'), import('dompurify')])
    cachedMd ??= new MarkdownIt({ html: false, linkify: true, breaks: true })
    cachedSanitize ??= DOMPurify.sanitize.bind(DOMPurify)
  }
  const html = cachedSanitize(cachedMd.render(markdown))
  rendered.set(markdown, html)
  return html
}

/** The release list's notes, if every one is rendered already. */
function renderedSections(releases: ReleaseEntry[]): { releases: ReleaseEntry[]; html: string[] } | null {
  const html = releases.map((release) => rendered.get(release.notes))
  return releases.length && html.every((h) => h !== undefined) ? { releases, html: html as string[] } : null
}

/** The panel, open. `anchor` is the title-bar button it hangs from. */
export default function UpdatePanel({ anchor }: { anchor: RefObject<HTMLButtonElement | null> }) {
  const phase = useUpdate((s) => s.phase)
  const version = useUpdate((s) => s.version)
  const notes = useUpdate((s) => s.notes)
  const releases = useUpdate((s) => s.releases)
  const truncated = useUpdate((s) => s.truncated)
  const url = useUpdate((s) => s.url)
  const publishedAt = useUpdate((s) => s.publishedAt)
  const error = useUpdate((s) => s.error)
  const linux = useUpdate((s) => s.linux)
  const channel = useUpdateChannel()
  const panel = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x: 0, y: 0, maxHeight: 420 })
  const [html, setHtml] = useState(() => (notes.trim() ? (rendered.get(notes) ?? '') : ''))
  // The rendered notes kept with the release list they came from, so a refresh can't show new
  // version headings over the previous list's notes.
  const [sections, setSections] = useState(() => renderedSections(releases))

  const busy = phase === 'checking' || phase === 'downloading' || phase === 'installing'
  // Up to date: say so, and leave the notes one click away. The link is for this version's own
  // notes, so a nightly waiting for the next stable release, whose latest release is older, has none.
  const latest = onLatest(phase, version)
  const ownNotes = !!version && version === __APP_VERSION__

  useEffect(() => {
    if (!notes.trim()) {
      setHtml('')
      return
    }
    let cancel = false
    void renderNotes(notes).then((notesHtml) => {
      if (!cancel) setHtml(notesHtml)
    })
    return () => {
      cancel = true
    }
  }, [notes])

  useEffect(() => {
    if (!releases.length) {
      setSections(null)
      return
    }
    let cancel = false
    void Promise.all(releases.map((release) => renderNotes(release.notes))).then((sectionsHtml) => {
      if (!cancel) setSections({ releases, html: sectionsHtml })
    })
    return () => {
      cancel = true
    }
  }, [releases])

  useLayoutEffect(() => {
    const place = () => {
      const rect = anchor.current?.getBoundingClientRect()
      const el = panel.current
      if (!rect || !el) return
      const width = el.offsetWidth
      const y = rect.bottom + 8
      setPos({
        x: Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 8)),
        y,
        maxHeight: Math.max(240, window.innerHeight - y - 8),
      })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [anchor, html, sections, phase])

  useEffect(() => {
    if (!hasOpenModal()) panel.current?.focus({ preventScroll: true })
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeUpdatePanel()
    }
    // A press anywhere else closes the panel. The button toggles it itself.
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node
      if (!panel.current?.contains(target) && !anchor.current?.contains(target)) closeUpdatePanel()
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('pointerdown', onDown, true)
    }
  }, [anchor])

  const primary = () => {
    if (phase === 'ready') {
      void runCommand('install-update')
      return
    }
    void checkForUpdates()
  }

  // The one thing to do here: install a downloaded update, or look again.
  const action = phase === 'ready' ? (isLinux ? 'Install' : 'Install and restart') : phase === 'error' ? 'Try again' : busy ? buttonLabel(phase) : 'Check again'
  const link = url && (!latest || ownNotes) ? (latest ? 'What’s new' : 'View on GitHub') : null

  return createPortal(
    <div
      ref={panel}
      tabIndex={-1}
      className="update-panel"
      role="dialog"
      aria-labelledby="update-title"
      style={{ left: pos.x, top: pos.y, maxHeight: pos.maxHeight }}
    >
      <header className="update-panel-head">
        <h2 id="update-title">{heading(phase, version)}</h2>
        <p>
          {busy && <Spinner size={11} />}
          {latest && <Check size={12} strokeWidth={2} />}
          {detail(phase, error, publishedAt, version, linux, channel)}
        </p>
      </header>
      {!latest && !(phase === 'error' && !html && !sections) && (
        <div
          className="update-notes"
          onClick={(e) => {
            const link = (e.target as HTMLElement).closest('a')
            const href = link?.getAttribute('href')
            if (!link || !href || href.startsWith('#')) return
            e.preventDefault()
            void openExternal(href)
          }}
        >
          {phase === 'checking' && !html && !sections ? (
            <p className="update-notes-empty">Fetching the release notes…</p>
          ) : sections ? (
            <>
              {sections.releases.map((release, i) => (
                <section key={release.version} className="update-release">
                  {sections.releases.length > 1 && (
                    <h3>
                      <a href={release.url}>{displayVersion(release.version)}</a>
                    </h3>
                  )}
                  <div dangerouslySetInnerHTML={{ __html: sections.html[i] ?? '' }} />
                </section>
              ))}
              {truncated && (
                <p className="update-release-link">
                  <a href={RELEASES_PAGE}>Earlier versions on GitHub</a>
                </p>
              )}
            </>
          ) : html ? (
            <div dangerouslySetInnerHTML={{ __html: html }} />
          ) : (
            <p className="update-notes-empty">{error ? 'The release notes couldn’t be loaded.' : 'This release has no notes.'}</p>
          )}
        </div>
      )}
      <footer className="update-panel-foot">
        {link && (
          <Button variant="quiet" className="update-link" onClick={() => void openExternal(url!)}>
            {link}
            <ArrowUpRight size={13} />
          </Button>
        )}
        <Button variant={phase === 'ready' ? 'primary' : 'default'} className="update-go" disabled={busy} onClick={primary}>
          {action}
        </Button>
      </footer>
    </div>,
    document.body,
  )
}
