import './version-history.css'
import { MoreHorizontal, Pencil, Search, X } from 'lucide-react'
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from 'react'
import type { FileVersion } from '../lib/platform'
import { losesMacros } from '../lib/officeTypes'
import * as platform from '../lib/platform'
import { formatVersionSize as formatSize, showVersionHistory, useVersionHistory } from '../state/modals'
import { readVersion } from '../lib/protection'
import { useWorkspace } from '../state/workspace'
import { Button, EmptyState, IconButton, Modal, PopoverMenu, Spinner, TextField } from './ui'
import { useVersionSearch } from './useVersionSearch'
import { dayName, timeOf, Timeline, whenOf } from './VersionTimeline'

export { formatSize, showVersionHistory, useVersionHistory }

// The engines that draw a version load the first time history opens.
const VersionPreview = lazy(() => import('./VersionPreview'))

const sourceNote = (v: FileVersion) => (v.source === 'original' ? 'Before Writan first saved it' : v.source === 'outside' ? 'Changed in another app' : null)

/** What a search came to, in a few words. */
function foundNote({ has, unread, searching }: NonNullable<ReturnType<typeof useVersionSearch>>) {
  if (searching) return 'Searching…'
  const where = has.size ? `In ${has.size} ${has.size === 1 ? 'version' : 'versions'}` : 'Not in any version'
  return unread ? `${where}. ${unread} couldn’t be read.` : where
}

export function VersionHistory() {
  const tabId = useVersionHistory((s) => s.tabId)
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === tabId))
  const close = useCallback(() => useVersionHistory.getState().show(null), [])
  const [versions, setVersions] = useState<FileVersion[] | null>(null)
  const [selected, setSelected] = useState<string | null>(null)
  // The version on screen: while the next one loads, the last stays up.
  const [shown, setShown] = useState<{ id: string; bytes: Uint8Array | null; why?: string } | null>(null)
  // The version whose preview has finished drawing.
  const [drawn, setDrawn] = useState<string | null>(null)
  const [renaming, setRenaming] = useState(false)
  const [menu, setMenu] = useState<{ x: number; y: number; id: string; opener?: HTMLElement } | null>(null)
  // Each version's bytes, read once, so scrubbing back and forth doesn't read them again.
  const reads = useRef(new Map<string, Promise<Uint8Array>>())
  const versionOf = useRef(new WeakMap<Uint8Array, string>())
  const dialogRef = useRef<HTMLDivElement>(null)
  const [query, setQuery] = useState('')
  // A version was picked, or something is being done with it, since the text was typed: a search leaves it there.
  const stay = useRef(false)
  const path = tab?.path ?? null

  const refresh = useCallback(async () => {
    if (!path) return
    const list = await platform.listVersions(path).catch(() => [])
    setVersions(list)
    setSelected((cur) => (cur && list.some((v) => v.id === cur) ? cur : (list[0]?.id ?? null)))
  }, [path])

  useEffect(() => {
    void refresh()
  }, [refresh])

  // Take the keyboard from the editor behind, which would otherwise still get what's typed.
  useEffect(() => {
    if (tabId) dialogRef.current?.focus()
  }, [tabId])

  // The tab closed underneath us.
  useEffect(() => {
    if (tabId && !tab) close()
  }, [tabId, tab, close])

  useEffect(() => {
    if (renaming || menu) stay.current = true
  }, [renaming, menu])

  const jump = useCallback((id: string) => {
    if (!stay.current) setSelected(id)
  }, [])
  const search = useVersionSearch(path, versions, query, jump)

  const version = versions?.find((v) => v.id === selected) ?? null
  const index = versions && version ? versions.indexOf(version) : -1
  const name = path?.split(/[\\/]/).pop() ?? ''

  // Read the version picked, then show it.
  useEffect(() => {
    if (!path || !version) return
    let live = true
    let read = reads.current.get(version.id)
    if (!read) {
      read = readVersion(path, version.id)
      read.catch(() => reads.current.delete(version.id))
      reads.current.set(version.id, read)
    }
    read.then(
      (bytes) => {
        versionOf.current.set(bytes, version.id)
        if (live) setShown({ id: version.id, bytes })
      },
      (err) => {
        console.warn('version read', err)
        if (!live) return
        setShown({ id: version.id, bytes: null, why: err instanceof Error ? err.message : undefined })
        setDrawn(version.id)
      },
    )
    return () => {
      live = false
    }
  }, [path, version])

  // Which version a drawing is of: by the time one finishes, another may have been picked.
  const onShown = useCallback((bytes: Uint8Array) => {
    const id = versionOf.current.get(bytes)
    if (id) setDrawn(id)
  }, [])

  const step = useCallback(
    (to: number) => {
      if (!versions?.length) return
      stay.current = true
      setSelected(versions[Math.max(0, Math.min(versions.length - 1, to))].id)
      setRenaming(false)
    },
    [versions],
  )

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement) {
        if (e.key === 'Escape') e.target.blur()
        return
      }
      if (document.querySelector('.menu')) return
      if (e.key === 'Escape') close()
      // In the version itself (a workbook's grid, a PDF), the arrow keys move around it.
      else if (e.target instanceof Element && e.target.closest('.vh-canvas')) return
      // The timeline runs oldest to newest, left to right; the list is newest first.
      else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') step(index + 1)
      else if (e.key === 'ArrowRight' || e.key === 'ArrowDown') step(index - 1)
      else if (e.key === 'Home') step(Infinity)
      else if (e.key === 'End') step(0)
      else return
      e.preventDefault()
      e.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [close, step, index])

  if (!tab || !path) return null
  const ext = path.split('.').pop() ?? ''
  const loading = !!version && drawn !== version.id
  // Workbooks and PDFs scroll inside their own view.
  const fills = ['xlsx', 'csv', 'pdf'].includes(tab.kind)

  const saveNow = async () => {
    if (!(await useWorkspace.getState().save(tab.id))) return
    // The copy is written just after the save returns.
    window.setTimeout(() => {
      setSelected(null)
      void refresh()
    }, 250)
  }

  const restore = async () => {
    if (!version) return
    stay.current = true
    const bytes = await readVersion(path, version.id).catch((err) => platform.showError(String((err as Error)?.message ?? err), 'Couldn’t read this version'))
    if (!bytes) return
    if (await losesMacros(bytes, path)) {
      const copy = await platform.confirmDialog(`This version has macros, and a .${ext} file can’t hold them. You can open it as a new document and save that with its macros.`, {
        title: 'This version can’t be restored here',
        okLabel: 'Open a copy',
        kind: 'info',
      })
      if (copy) await openCopy(version)
      return
    }
    const day = dayName(version.time)
    const when = `${day === 'Today' || day === 'Yesterday' ? day.toLowerCase() : day} at ${timeOf(version.time)}`
    const ok = await platform.confirmDialog(
      `The document goes back to how it was ${day === 'Today' || day === 'Yesterday' ? when : `on ${when}`}. What it is now stays in the history, so you can come back to it.`,
      {
        title: `Restore this version of “${tab.title}”?`,
        okLabel: 'Restore',
        kind: 'info',
      },
    )
    if (!ok) return
    if (await useWorkspace.getState().restoreVersion(tab.id, bytes, `Restored from ${when}`)) {
      window.setTimeout(() => {
        setSelected(null)
        void refresh()
      }, 250)
    }
  }

  const openCopy = async (v: FileVersion) => {
    const bytes = await platform.readVersion(path, v.id)
    const stamp = new Date(v.time).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }).replace(/[/:]/g, '.')
    const id = useWorkspace.getState().openUnsaved(bytes, `${tab.title} (${v.label || stamp}).${ext}`, { near: path, password: tab.password })
    if (id) close()
  }

  const remove = async (v: FileVersion) => {
    const ok = await platform.confirmDialog('This copy is deleted for good.', { title: 'Delete this version?', okLabel: 'Delete', danger: true })
    if (!ok) return
    await platform.deleteVersion(path, v.id)
    reads.current.delete(v.id)
    await refresh()
  }

  const rename = async (label: string) => {
    setRenaming(false)
    if (!version || label.trim() === (version.label ?? '')) return
    await platform.labelVersion(path, version.id, label.trim() || null)
    await refresh()
  }

  const menuVersion = menu && versions?.find((v) => v.id === menu.id)
  return (
    <Modal onClose={close} dim="light" className="vh-layer">
      <div ref={dialogRef} tabIndex={-1} className="vh" role="dialog" aria-modal="true" aria-label={`Version history of ${tab.title}`}>
        <div className="vh-canvas" tabIndex={fills ? undefined : 0} data-loading={loading || undefined} data-fill={fills || undefined}>
          {versions?.length === 0 ? (
            <div className="vh-center">
              <EmptyState>No versions yet. Each time you save (or autosave), Writan keeps a copy here.</EmptyState>
            </div>
          ) : shown && !shown.bytes ? (
            <div className="vh-center">
              <EmptyState>{shown.why ?? 'This version couldn’t be read.'}</EmptyState>
            </div>
          ) : (
            <>
              {shown?.bytes && (
                <Suspense fallback={null}>
                  <VersionPreview kind={tab.kind} bytes={shown.bytes} name={name} onShown={onShown} />
                </Suspense>
              )}
              {loading && drawn === null && (
                <div className="vh-center vh-spinner">
                  <Spinner />
                </div>
              )}
            </>
          )}
        </div>

        <div className="vh-dock">
          <header className="vh-head">
            <div className="vh-title">
              {version && renaming ? (
                <TextField
                  className="vh-rename"
                  autoFocus
                  defaultValue={version.label ?? ''}
                  placeholder="Name this version. Named versions are always kept."
                  onBlur={(e) => void rename(e.currentTarget.value)}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void rename(e.currentTarget.value)
                    if (e.key === 'Escape') setRenaming(false)
                  }}
                />
              ) : version ? (
                <button type="button" className="vh-name" title="Name this version (named versions are always kept)" onClick={() => setRenaming(true)}>
                  <h2>{version.label || whenOf(version.time)}</h2>
                  <Pencil size={13} />
                </button>
              ) : (
                <h2>{tab.title}</h2>
              )}
              {version && (
                <p className="vh-sub">
                  {(() => {
                    const facts = [version.label && whenOf(version.time), index === 0 && 'Latest', sourceNote(version), index === versions!.length - 1 && 'Oldest kept'].filter(Boolean)
                    return facts.length > 0 && <span>{facts.join(', ')}</span>
                  })()}
                </p>
              )}
            </div>
            {tab.kind === 'docx' && !!versions?.length && (
              <div className="vh-search">
                <span className="vh-found" role="status" aria-busy={search?.searching}>
                  {search && foundNote(search)}
                </span>
                <TextField
                  icon={<Search size={13} className="faint" />}
                  aria-label="Find text in versions"
                  placeholder="Find text in versions"
                  value={query}
                  onChange={(e) => {
                    stay.current = false
                    setQuery(e.currentTarget.value)
                  }}
                />
              </div>
            )}
            <div className="vh-actions">
              {version && (
                <>
                  <IconButton
                    label="More"
                    onClick={(e) => {
                      const r = e.currentTarget.getBoundingClientRect()
                      setMenu({ x: r.right, y: r.bottom + 4, id: version.id, opener: e.currentTarget })
                    }}
                  >
                    <MoreHorizontal size={16} />
                  </IconButton>
                  <Button
                    variant="primary"
                    disabled={loading || (index === 0 && !tab.dirty)}
                    title={index === 0 && !tab.dirty ? 'This is how the document is now' : undefined}
                    onClick={() => void restore()}
                  >
                    Restore
                  </Button>
                </>
              )}
              {version && <span className="vh-sep" />}
              <IconButton label="Close (Esc)" onClick={close}>
                <X size={16} />
              </IconButton>
            </div>
          </header>

          {(!!versions?.length || tab.dirty) && (
            <footer className="vh-foot">
              {!!versions?.length && <Timeline versions={versions} index={index} onPick={step} found={search?.has} />}
              {tab.dirty && (
                <Button className="vh-save" onClick={() => void saveNow()} title="Save the document now, as a new version">
                  Save version
                </Button>
              )}
            </footer>
          )}
        </div>
      </div>
      {menu && menuVersion && (
        <PopoverMenu
          anchor={{ x: menu.x, y: menu.y, align: 'end' }}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            {
              label: menuVersion.label ? 'Rename…' : 'Name this version…',
              onSelect: () => {
                setSelected(menuVersion.id)
                setRenaming(true)
              },
            },
            { label: 'Open as a copy', onSelect: () => void openCopy(menuVersion) },
            { label: 'Delete version', danger: true, separatorBefore: true, onSelect: () => void remove(menuVersion) },
          ]}
        />
      )}
    </Modal>
  )
}
