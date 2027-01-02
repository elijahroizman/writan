import { ArrowRightLeft, Check, CircleAlert, ClipboardCopy, Columns2, Copy, FileDown, FileStack, FileWarning, FolderOpen, History, Menu, Minus, PanelLeft, PanelRight, Pencil, Plus, Save, SaveOff, Square, Users, X } from 'lucide-react'
import { memo, useCallback, useEffect, useRef, useState } from 'react'
import { showDialog } from '../lib/dialogs'
import { autosaveBlock, retryAutosave, useAutosaveStatus } from '../lib/autosave'
import { isDevCopy, isLinux, isMac, isOmarchy, isTauri, isWindows, listen, revealInFinder, revealLabel } from '../lib/platform'
import { focusActiveEditorIfIdle, isShown } from '../lib/editorFocus'
import { keyLabel } from '../lib/keys'
import { NARROW_TITLEBAR, useTileFit } from '../state/tileFit'
import { alsoElsewhere } from '../lib/keptOutFile'
import { displayPath, isRemotePath, isServerPath } from '../lib/remote'
import { useAi } from '../state/ai'
import { isKeptOut, letAgentsIn, useKeptOut } from '../state/keptOut'
import { useEnabledKinds } from '../state/latex'
import { useProvider } from '../state/provider'
import { useSettings } from '../state/settings'
import { keysFor, pressed, withKeys } from '../state/shortcuts'
import { canRename, groupMembers, HOME_TAB_ID, sessionOf, SPLIT_KINDS, stripEntries, useWorkspace, type DocTab } from '../state/workspace'
import type { DocKind } from '../lib/kinds'
import { commandAvailable, pickSplit, runCommand } from '../App'
import { keeperOf, useCollab } from '../collab/state'
import { convertedFrom, newName } from '../lib/oldFormats'
import { canExportMarkdown, canIncludeInPdfBundle, targetsForKind } from '../lib/convertMeta'
import { showSharePanel, showVersionHistory, useConvertDialog, useRenaming } from '../state/modals'
import { useRenderReport } from '../state/renderReport'
import { AgentUndoButton } from './AgentUndoButton'
import { canShare, ShareButton, ShareFaces } from './ShareButton'
import { UpdateButton } from './UpdateButton'
import { warmEditor } from './editorLoader'
import { usePanels } from './Workbench'
import { IconButton, KindIcon, Logo, PopoverMenu } from './ui'

interface TabItemProps {
  id: string
  /** Set for a group of pictures: closing the tab closes them all. */
  group?: string
  title: string
  kind: DocKind
  path?: string
  dirty: boolean
  active: boolean
  beside: boolean
  dragDx: number | undefined
  setRef(id: string, el: HTMLDivElement | null): void
  onStartDrag(e: React.PointerEvent, id: string): void
  onContext(id: string, x: number, y: number): void
}

const TabItem = memo(function TabItem({ id, group, title, kind, path, dirty, active, beside, dragDx, setRef, onStartDrag, onContext }: TabItemProps) {
  const sharedTab = useCollab((s) => s[id])
  // Someone else's shared document has nothing unsaved here: they have the changes.
  const isDirty = dirty && keeperOf(id) === null
  const dragging = dragDx !== undefined
  const isShared = (sharedTab?.status === 'live' || sharedTab?.status === 'connecting') && !sharedTab.private
  return (
    <div
      ref={(el) => setRef(id, el)}
      role="tab"
      aria-selected={active}
      className={`tab ${active ? 'active' : ''} ${beside ? 'beside' : ''} ${isDirty ? 'dirty' : ''} ${dragging ? 'dragging' : ''}`}
      title={path ? (isRemotePath(path) ? displayPath(path) : path) : title}
      style={dragging ? { transform: `translateX(${dragDx}px)` } : undefined}
      onPointerDown={(e) => onStartDrag(e, id)}
      // Prevent mousedown from blurring the newly activated tab's editor back to document.body
      // right after onPointerDown activates and focuses it.
      onMouseDown={(e) => {
        if (e.button === 0 && !(e.target as HTMLElement).closest('.tab-close')) e.preventDefault()
      }}
      onAuxClick={(e) => {
        if (e.button === 1) void closeEntry(id, group)
      }}
      onContextMenu={(e) => {
        e.preventDefault()
        useWorkspace.getState().activate(id)
        onContext(id, e.clientX, e.clientY)
      }}
    >
      <span className="tab-icon">
        <KindIcon kind={kind} size={15} />
      </span>
      <span className="tab-title">{title}</span>
      {isShared && (
        <span className="tab-shared" title={sharedTab.role === 'host' ? 'Shared on your network' : 'A shared document'}>
          <Users size={12} />
        </span>
      )}
      <button
        type="button"
        className="tab-close"
        aria-label={isDirty ? `Close ${title} (unsaved changes)` : `Close ${title}`}
        title={withKeys(isDirty ? 'Unsaved changes — close' : 'Close', 'close-tab')}
        onClick={(e) => {
          e.stopPropagation()
          void closeEntry(id, group)
        }}
      >
        <span className="dirty-dot" style={isDirty ? undefined : { display: 'none' }} />
        <X size={13} className="x" />
      </button>
    </div>
  )
})

const renameTab = (id: string) => {
  const tab = useWorkspace.getState().tabs.find((t) => t.id === id)
  if (tab) useRenaming.setState({ on: tab.path ? { path: tab.path } : { tabId: id } })
}

/** Whether agents may work in a tab's document, or in a group's pictures see them. Nothing when none can come: they're
 * off, no provider is chosen, and it isn't shared from here, where others bring theirs. */
function agentsItem(tabs: DocTab[]) {
  const shares = tabs.map((t) => useCollab.getState()[t.id])
  if (!useAi.getState().agents && !useProvider.getState().provider && !shares.some((s) => s?.role === 'host' && !s.private)) return []
  const on = !tabs.some(isKeptOut)
  return [
    {
      label: 'Let agents in',
      checked: on,
      // Whoever shares it decides for everyone.
      disabled: shares.some((s) => s?.role === 'guest' && s.agents === false && (s.status === 'live' || s.status === 'connecting')),
      onSelect: () => {
        const open = () => useWorkspace.getState().tabs
        for (const t of tabs) {
          letAgentsIn(t, !on, open(), sessionOf)
          if (t.path) void alsoElsewhere(t.path, !on, open, sessionOf)
        }
      },
    },
  ]
}

/** Hyprland tiles the window on Omarchy, so the tab strip doesn't move it or maximize it there. */
const dragRegion = isOmarchy ? {} : { 'data-tauri-drag-region': true }

const closeEntry = (id: string, group?: string) => (group ? useWorkspace.getState().closeGroup(group) : useWorkspace.getState().closeTab(id))


/** Windows and Linux windows are frameless, with no native menu bar or caption. The menus and the
 * window buttons sit in the tab strip, so the top of the window is one strip, as on a Mac. */
const frameless = isTauri && (isWindows || isLinux)

/** Where a menu opens, and the button that takes the focus back when the keyboard opened it. */
interface MenuAt {
  x: number
  y: number
  opener?: HTMLElement
}

/** File, View and Help, in order, and the keys that open each one. */
const APP_MENUS = ['file', 'view', 'help'] as const
type AppMenuKind = (typeof APP_MENUS)[number]
const MENU_KEYS: Record<AppMenuKind, string> = { file: 'Alt+F', view: 'Alt+V', help: 'Alt+H' }

const onMenus = () => document.activeElement?.classList.contains('app-menu-button') ?? false
/** From the menus back to the document. */
function leaveMenus() {
  if (!onMenus()) return
  ;(document.activeElement as HTMLElement).blur()
  focusActiveEditorIfIdle()
}

/**
 * The menus by keyboard, as in other Windows and Linux apps: Alt moves to them, and Alt+F, Alt+V
 * and Alt+H open one. Alt again, or Esc, goes back to the document.
 */
function useMenuKeys(open: (kind: AppMenuKind, opener: HTMLElement) => void) {
  const latest = useRef(open)
  latest.current = open
  useEffect(() => {
    if (!frameless) return
    const button = (kind: AppMenuKind) => document.querySelector<HTMLElement>(`.app-menu-button[data-menu='${kind}']`) ?? document.querySelector<HTMLElement>('.app-menu-button')
    // Nothing opens over a dialog, another menu or a slideshow.
    const busy = () => [...document.querySelectorAll('.modal-backdrop, .dialog-backdrop, .menu-backdrop, .present, .presenter')].some(isShown)
    // Alt went down, and nothing was pressed or clicked since. Followed in the capture phase, since a
    // shortcut that runs stops there.
    let alone = false
    const follow = (e: KeyboardEvent) => {
      alone = e.key === 'Alt' && !e.ctrlKey && !e.shiftKey && !e.metaKey && (alone || !e.repeat)
    }
    const down = (e: KeyboardEvent) => {
      if (e.defaultPrevented || busy()) return
      if (e.key === 'Escape') {
        if (!onMenus()) return
        // Used here, so it doesn't leave focus mode too.
        e.preventDefault()
        return leaveMenus()
      }
      const kind = APP_MENUS.find((k) => pressed(e, MENU_KEYS[k]))
      const opener = kind && button(kind)
      if (!opener) return
      e.preventDefault()
      latest.current(kind, opener)
    }
    const up = (e: KeyboardEvent) => {
      if (e.key !== 'Alt' || !alone) return
      alone = false
      if (busy()) return
      e.preventDefault()
      if (onMenus()) leaveMenus()
      else button('file')?.focus()
    }
    const forget = () => (alone = false)
    window.addEventListener('keydown', follow, true)
    window.addEventListener('keydown', down)
    window.addEventListener('keyup', up)
    window.addEventListener('pointerdown', forget, true)
    window.addEventListener('wheel', forget, { capture: true, passive: true })
    window.addEventListener('blur', forget)
    return () => {
      window.removeEventListener('keydown', follow, true)
      window.removeEventListener('keydown', down)
      window.removeEventListener('keyup', up)
      window.removeEventListener('pointerdown', forget, true)
      window.removeEventListener('wheel', forget, true)
      window.removeEventListener('blur', forget)
    }
  }, [])
}

function AppMenuButton({ label, kind, open, setOpen }: { label: string; kind: AppMenuKind; open: boolean; setOpen: (at: MenuAt | null) => void }) {
  return (
    <button
      type="button"
      data-menu={kind}
      className={`app-menu-button ${open ? 'open' : ''}`}
      onClick={(e) => {
        if (open) setOpen(null)
        else {
          const r = e.currentTarget.getBoundingClientRect()
          setOpen({ x: r.left, y: r.bottom + 6, opener: e.detail ? undefined : e.currentTarget })
        }
      }}
    >
      {label}
    </button>
  )
}

function WindowControls() {
  const [maximized, setMaximized] = useState(false)
  useEffect(() => {
    let unlisten: (() => void) | undefined
    void import('@tauri-apps/api/window').then(async ({ getCurrentWindow }) => {
      const win = getCurrentWindow()
      setMaximized(await win.isMaximized())
      unlisten = await win.onResized(async () => setMaximized(await win.isMaximized()))
    })
    return () => unlisten?.()
  }, [])
  const win = async () => (await import('@tauri-apps/api/window')).getCurrentWindow()
  // For Snap Layouts, Windows answers for the maximize button while the pointer is on it
  // (src-tauri/src/snap.rs), and says what the pointer does there.
  const controls = useRef<HTMLDivElement>(null)
  const [pointer, setPointer] = useState('leave')
  useEffect(() => {
    if (!isWindows) return
    const unlisten = listen<string>('maximize-button', (does) => {
      setPointer(does === 'click' ? 'hover' : does)
      if (does !== 'click') return
      // Not through a slideshow or a dialog that opened over it.
      const button = controls.current?.querySelector('.window-control:nth-child(2)')
      const r = button?.getBoundingClientRect()
      if (r && button?.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2))) void win().then((w) => w.toggleMaximize())
    })
    return () => void unlisten.then((stop) => stop())
  }, [])
  const cover = async (e: React.PointerEvent<HTMLButtonElement>) => {
    if (!isWindows || e.pointerType !== 'mouse' || e.buttons) return
    const r = e.currentTarget.getBoundingClientRect()
    const [x, y, width, height] = [r.x, r.y, r.width, r.height].map((px) => Math.round(px * devicePixelRatio))
    const { invoke } = await import('@tauri-apps/api/core')
    await invoke('cover_maximize_button', { x, y, width, height }).catch((err) => console.warn('Snap Layouts', err))
  }
  return (
    <div className="window-controls" ref={controls}>
      <IconButton label="Minimize" className="window-control" onClick={() => void win().then((w) => w.minimize())}>
        <Minus size={15} />
      </IconButton>
      <IconButton label={maximized ? 'Restore' : 'Maximize'} className={`window-control ${pointer}`} onPointerEnter={(e) => void cover(e)} onClick={() => void win().then((w) => w.toggleMaximize())}>
        {maximized ? <Copy size={12} className="restore-icon" /> : <Square size={12} />}
      </IconButton>
      <IconButton label="Close" className="window-control window-close" onClick={() => void win().then((w) => w.close())}>
        <X size={15} />
      </IconButton>
    </div>
  )
}

function commandItem(id: string, label: string, separatorBefore = false) {
  return {
    label,
    shortcut: keysFor(id),
    disabled: !commandAvailable(id),
    separatorBefore,
    onSelect: () => void runCommand(id),
  }
}

/** The common commands only, as in the Mac's menus (src-tauri/src/menu.rs): ⌘K has them all. */
function appMenuItems() {
  return {
    file: [
      commandItem('new-tab', 'New Tab'),
      commandItem('new', 'New…'),
      commandItem('open', 'Open…'),
      commandItem('save', 'Save', true),
      commandItem('save-as', 'Save As…'),
      commandItem('export-pdf', 'Export as PDF', true),
      commandItem('print', 'Print…'),
      commandItem('close-tab', 'Close Tab', true),
      commandItem('reopen-tab', 'Reopen Closed Tab'),
      commandItem('settings', 'Settings…', true),
      commandItem('quit', 'Exit'),
    ],
    view: [
      commandItem('command-palette', 'Command Palette…'),
      commandItem('toggle-left', 'Toggle Sidebar', true),
      commandItem('toggle-right', 'Toggle Inspector'),
      commandItem('zoom-in', 'Zoom In', true),
      commandItem('zoom-out', 'Zoom Out'),
      commandItem('zoom-reset', 'Reset Zoom'),
      commandItem('focus-mode', 'Focus Mode', true),
      commandItem('toggle-fullscreen', 'Full Screen', true),
    ],
    help: [...(isDevCopy ? [] : [commandItem('check-updates', 'Check for Updates…')]), commandItem('join-shared', 'Join a Shared Document…')],
  }
}

export function TitleBar() {
  const tabs = useWorkspace((s) => s.tabs)
  const activeId = useWorkspace((s) => s.activeId)
  const split = useWorkspace((s) => s.split)
  const { activate, closeTab, moveTab, newDocument, openDialog, duplicateTab, closeOthers, splitWith } = useWorkspace.getState()
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const [appMenu, setAppMenu] = useState<(MenuAt & { kind: AppMenuKind; fromDocument?: boolean }) | null>(null)
  // In a narrow Hyprland tile, File, View and Help fold into one button.
  const [menuMenu, setMenuMenu] = useState<MenuAt | null>(null)
  const narrow = useTileFit((s) => s.width < NARROW_TITLEBAR)
  useMenuKeys((kind, opener) => {
    const r = opener.getBoundingClientRect()
    setAppMenu({ kind, x: r.left, y: r.bottom + 6, opener, fromDocument: !onMenus() })
  })
  const closeAppMenu = () => {
    setAppMenu(null)
    // Once the menu has given its button the focus, and the item picked has had its chance to take it.
    if (appMenu?.fromDocument) requestAnimationFrame(leaveMenus)
  }
  const kinds = useEnabledKinds()
  // The tab's menu stays open when agents are let in or not.
  useKeptOut()
  const [tabMenu, setTabMenu] = useState<{ x: number; y: number; id: string } | null>(null)
  const [fullscreen, setFullscreen] = useState(false)
  const [drag, setDrag] = useState<{ id: string; dx: number } | null>(null)
  const tabRefs = useRef(new Map<string, HTMLDivElement>())
  const scrollRef = useRef<HTMLDivElement>(null)

  const setTabRef = useCallback((id: string, el: HTMLDivElement | null) => {
    if (el) tabRefs.current.set(id, el)
    else tabRefs.current.delete(id)
  }, [])
  const openTabContext = useCallback((id: string, x: number, y: number) => setTabMenu({ x, y, id }), [])

  // Traffic lights disappear in full screen, so reclaim their space.
  useEffect(() => {
    if (!isTauri || !isMac) return
    let unlisten: (() => void) | undefined
    void import('@tauri-apps/api/window').then(async ({ getCurrentWindow }) => {
      const win = getCurrentWindow()
      setFullscreen(await win.isFullscreen())
      unlisten = await win.onResized(async () => setFullscreen(await win.isFullscreen()))
    })
    return () => unlisten?.()
  }, [])

  // Tabs that don't fit scroll; the one in front is always in view, after it has its final width
  // (a new tab's name comes a moment after the tab).
  const activeTitle = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId)?.title)
  useEffect(() => {
    const frame = requestAnimationFrame(() => {
      const box = scrollRef.current
      const tab = tabRefs.current.get(activeId)
      if (!box || !tab) return
      const b = box.getBoundingClientRect()
      const r = tab.getBoundingClientRect()
      if (r.left < b.left) box.scrollLeft -= b.left - r.left
      else if (r.right > b.right) box.scrollLeft += r.right - b.right
    })
    return () => cancelAnimationFrame(frame)
  }, [activeId, tabs.length, activeTitle])

  /** Pointer-driven reordering (HTML5 drag-and-drop is owned by the native file drop handler). */
  const startDrag = useCallback((e: React.PointerEvent, id: string) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest('.tab-close')) return
    // Clicking a tab runs on pointerdown, before mousedown blurs an input in a floating panel
    // (such as the Theme Editor). Blur first so the clicked tab's editor can take focus.
    if (document.activeElement instanceof HTMLElement && !e.currentTarget.contains(document.activeElement)) {
      document.activeElement.blur()
    }
    // Activating the tab can scroll it into view, and the strip can scroll mid-drag; the tab moves with it.
    const scroll0 = scrollRef.current?.scrollLeft ?? 0
    activate(id)
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const rectOf = (tabId: string | undefined) => (tabId ? tabRefs.current.get(tabId)?.getBoundingClientRect() : undefined)
    // Where the pointer would be if the tab hadn't moved; shifts as the tab swaps places.
    let anchorX = e.clientX
    let moved = false

    const onMove = (ev: PointerEvent) => {
      if (!moved && Math.abs(ev.clientX - anchorX) < 4) return
      moved = true
      const ws = useWorkspace.getState()
      const order = stripEntries(ws.tabs, ws.activeId).map((e) => e.id)
      const index = order.indexOf(id)
      const next = rectOf(order[index + 1])
      const prev = rectOf(order[index - 1])
      if (next && ev.clientX > next.left + next.width / 2) {
        moveTab(id, index + 1)
        anchorX += next.width + 2
      } else if (prev && ev.clientX < prev.left + prev.width / 2) {
        moveTab(id, index - 1)
        anchorX -= prev.width + 2
      }
      setDrag({ id, dx: ev.clientX - anchorX + (scrollRef.current?.scrollLeft ?? 0) - scroll0 })
    }
    const onUp = () => {
      el.removeEventListener('pointermove', onMove)
      el.removeEventListener('pointerup', onUp)
      el.removeEventListener('pointercancel', onUp)
      setDrag(null)
    }
    el.addEventListener('pointermove', onMove)
    el.addEventListener('pointerup', onUp)
    el.addEventListener('pointercancel', onUp)
  }, [activate, moveTab])

  return (
    <header className={`titlebar ${isMac && isTauri ? 'mac' : ''} ${frameless ? 'frameless' : ''} ${frameless && isWindows ? 'windows' : ''} ${isOmarchy ? 'tiled' : ''} ${fullscreen ? 'fullscreen' : ''}`} {...dragRegion}>
      {frameless && (
        <div className="app-menubar">
          {narrow ? (
            <IconButton
              label="Menu"
              className={`app-menu-button ${menuMenu ? 'open' : ''}`}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                setMenuMenu(menuMenu ? null : { x: r.left, y: r.bottom + 6, opener: e.detail ? undefined : e.currentTarget })
              }}
            >
              <Menu size={15} />
            </IconButton>
          ) : (
            <>
              <AppMenuButton label="File" kind="file" open={appMenu?.kind === 'file'} setOpen={(at) => setAppMenu(at && { kind: 'file', ...at })} />
              <AppMenuButton label="View" kind="view" open={appMenu?.kind === 'view'} setOpen={(at) => setAppMenu(at && { kind: 'view', ...at })} />
              <AppMenuButton label="Help" kind="help" open={appMenu?.kind === 'help'} setOpen={(at) => setAppMenu(at && { kind: 'help', ...at })} />
            </>
          )}
        </div>
      )}
      <div className="tabs" role="tablist" {...dragRegion}>
        <div
          role="tab"
          aria-selected={activeId === HOME_TAB_ID}
          aria-label="Home"
          className={`tab tab-home ${activeId === HOME_TAB_ID ? 'active' : ''}`}
          title={`Home (${keyLabel('Mod+1')})`}
          onPointerDown={(e) => {
            if (document.activeElement instanceof HTMLElement && !e.currentTarget.contains(document.activeElement)) {
              document.activeElement.blur()
            }
            activate(HOME_TAB_ID)
          }}
        >
          <Logo size={18} variant="mark" />
        </div>
        <div
          className="tabs-scroll"
          ref={scrollRef}
          {...dragRegion}
          onWheel={(e) => {
            // A mouse wheel scrolls the tabs sideways; a trackpad already does.
            if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) e.currentTarget.scrollLeft += e.deltaY
          }}
        >
          {stripEntries(tabs, activeId).map((entry) => {
            const tab = entry.members.find((t) => t.id === entry.id)!
            const active = entry.members.some((t) => t.id === activeId)
            const beside = !active && !!split?.includes(tab.id)
            const pictures = entry.group ? entry.members : null
            return (
              <TabItem
                // A group's tab stays the same element as its picture in front changes.
                key={entry.group ?? tab.id}
                id={tab.id}
                group={entry.group}
                title={pictures ? `${pictures.length} images` : tab.title}
                kind={tab.kind}
                path={pictures ? pictures.map((t) => t.title).join('\n') : (tab.path ?? undefined)}
                dirty={pictures ? pictures.some((t) => t.dirty) : tab.dirty}
                active={active}
                beside={beside}
                dragDx={drag?.id === tab.id ? drag.dx : undefined}
                setRef={setTabRef}
                onStartDrag={startDrag}
                onContext={openTabContext}
              />
            )
          })}
        </div>
      </div>
      <IconButton
        label="New"
        className="new-tab-btn"
        aria-label="New"
        title="New document or open a file"
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          setMenu({ x: r.left, y: r.bottom + 6 })
        }}
      >
        <Plus size={15} />
      </IconButton>
      <div className="titlebar-spacer" {...dragRegion} />
      <div className="titlebar-end">
        <AutosaveChip />
        {!isDevCopy && <UpdateButton />}
        <AgentUndoButton tabId={activeId} />
        <ShareFaces />
        <ShareButton />
        <PanelToggles />
      </div>
      {/* Hyprland has no minimize, tiles instead of maximizing, and closes with Super+W. */}
      {frameless && !isOmarchy && <WindowControls />}
      {menuMenu && (
        <PopoverMenu
          anchor={menuMenu}
          opener={menuMenu.opener}
          onClose={() => setMenuMenu(null)}
          items={APP_MENUS.map((kind) => ({
            label: { file: 'File', view: 'View', help: 'Help' }[kind],
            onSelect: () => setAppMenu({ kind, ...menuMenu }),
          }))}
        />
      )}
      {appMenu && <PopoverMenu key={appMenu.kind} anchor={appMenu} opener={appMenu.opener} onClose={closeAppMenu} items={appMenuItems()[appMenu.kind].map((item) => ({ ...item, onSelect: () => (item.onSelect(), void requestAnimationFrame(leaveMenus)) }))} />}
      {tabMenu && tabs.find((t) => t.id === tabMenu.id)?.group && (
        <PopoverMenu
          anchor={tabMenu}
          onClose={() => setTabMenu(null)}
          items={[
            {
              label: 'Export as PDF…',
              icon: <FileDown size={14} />,
              onSelect: () => void import('../lib/imageSet').then((m) => m.exportImageSet(tabs.find((t) => t.id === tabMenu.id)!.group!)),
            },
            ...agentsItem(groupMembers(tabs, tabs.find((t) => t.id === tabMenu.id)!.group!)),
            { label: 'Close tab', shortcut: keysFor('close-tab'), separatorBefore: true, onSelect: () => void closeEntry(tabMenu.id, tabs.find((t) => t.id === tabMenu.id)?.group) },
            { label: 'Close other tabs', onSelect: () => void closeOthers(tabMenu.id) },
          ]}
        />
      )}
      {tabMenu && !tabs.find((t) => t.id === tabMenu.id)?.group && (
        <PopoverMenu
          anchor={tabMenu}
          onClose={() => setTabMenu(null)}
          items={[
            ...(tabs.some((t) => t.id === tabMenu.id && canRename(t)) ? [{ label: 'Rename…', icon: <Pencil size={14} />, onSelect: () => renameTab(tabMenu.id) }] : []),
            { label: 'Duplicate tab', icon: <Copy size={14} />, shortcut: keysFor('duplicate-tab'), onSelect: () => void duplicateTab(tabMenu.id) },
            { label: 'This document looks wrong…', icon: <FileWarning size={14} />, onSelect: () => {
              useWorkspace.getState().activate(tabMenu.id)
              useRenderReport.getState().open(tabMenu.id)
            } },
            ...(split?.includes(tabMenu.id)
              ? [{ label: 'Close split view', icon: <Columns2 size={14} />, onSelect: () => void splitWith(null) }]
              : SPLIT_KINDS.has(tabs.find((t) => t.id === tabMenu.id)?.kind as DocKind)
                ? [{ label: 'Open to the side…', icon: <Columns2 size={14} />, onSelect: () => void openBeside(tabMenu.id) }]
                : []),
            ...(canShare(tabMenu.id)
              ? [
                  {
                    label: useCollab.getState()[tabMenu.id] && !useCollab.getState()[tabMenu.id].private ? 'Sharing…' : isTauri ? 'Share…' : 'Share on your network…',
                    icon: <Users size={14} />,
                    onSelect: () => showSharePanel(tabMenu.id),
                  },
                ]
              : []),
            ...agentsItem(tabs.filter((t) => t.id === tabMenu.id)),
            ...(() => {
              const t = tabs.find((x) => x.id === tabMenu.id)
              if (!t) return []
              const out: { label: string; icon?: React.ReactNode; separatorBefore?: boolean; onSelect(): void }[] = []
              if (targetsForKind(t.kind).length > 0) {
                out.push({
                  label: 'Convert file…',
                  icon: <ArrowRightLeft size={14} />,
                  separatorBefore: true,
                  onSelect: () => useConvertDialog.getState().openConvert(t.id),
                })
              }
              if (canExportMarkdown(t.kind)) {
                out.push({
                  label: 'Copy as Markdown (LLM)',
                  icon: <ClipboardCopy size={14} />,
                  onSelect: () => void import('../lib/convert').then((m) => m.copyTabAsMarkdown(t.id)),
                })
              }
              if (tabs.some((x) => canIncludeInPdfBundle(x.kind))) {
                out.push({
                  label: 'Bundle open files to PDF…',
                  icon: <FileStack size={14} />,
                  onSelect: () => useConvertDialog.getState().openBundle(),
                })
              }
              return out
            })(),
            // A file on another computer has no folder here to show, and only a server keeps versions.
            ...(isTauri && tabs.find((t) => t.id === tabMenu.id)?.path && !isRemotePath(tabs.find((t) => t.id === tabMenu.id)?.path)
              ? [
                  { label: revealLabel, icon: <FolderOpen size={14} />, onSelect: () => void revealInFinder(tabs.find((t) => t.id === tabMenu.id)!.path!) },
                  { label: 'Version history…', icon: <History size={14} />, onSelect: () => showVersionHistory(tabMenu.id) },
                ]
              : isServerPath(tabs.find((t) => t.id === tabMenu.id)?.path)
                ? [{ label: 'Version history…', icon: <History size={14} />, onSelect: () => showVersionHistory(tabMenu.id) }]
                : []),
            { label: 'Close tab', shortcut: keysFor('close-tab'), separatorBefore: true, onSelect: () => void closeTab(tabMenu.id) },
            { label: 'Close other tabs', onSelect: () => void closeOthers(tabMenu.id) },
          ]}
        />
      )}
      {menu && (
        <PopoverMenu
          anchor={menu}
          onClose={() => setMenu(null)}
          items={[
            ...kinds
              .filter((k) => k.create)
              .map((k) => ({ label: k.create!.title, icon: <KindIcon kind={k.id} />, onIntent: () => warmEditor(k.id), onSelect: () => newDocument(k.id) })),
            { label: 'Open…', icon: <FolderOpen size={14} />, shortcut: keysFor('open'), onSelect: () => void openDialog(), separatorBefore: true },
          ]}
        />
      )}
    </header>
  )
}

/** Right-clicking a tab brings it to the front, so “to the side” means beside the tab that was there before. */
let previousActive: string | null = null
useWorkspace.subscribe((s, prev) => {
  if (s.activeId !== prev.activeId) previousActive = prev.activeId
})

/**
 * Split view with this tab on the right of the Word document or PDF that was in front. With
 * nothing like that to go beside, pick what goes beside it.
 */
async function openBeside(id: string) {
  const ws = useWorkspace.getState()
  const prev = previousActive && previousActive !== id ? ws.tabs.find((t) => t.id === previousActive) : undefined
  if (prev && SPLIT_KINDS.has(prev.kind)) {
    ws.activate(prev.id)
    await ws.splitWith(id)
    return
  }
  ws.activate(id)
  pickSplit(id)
}

/** The sidebar and inspector toggles for the tab in front, at the title bar's right end. */
function PanelToggles() {
  const activeId = useWorkspace((s) => s.activeId)
  const kind = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId)?.kind)
  const panels = usePanels((s) => s[activeId])
  if (!kind || !panels || (!panels.left && !panels.right)) return null
  const ws = useWorkspace.getState()
  return (
    <span className="panel-toggles">
      <IconButton
        label={withKeys(panels.leftOpen ? 'Hide sidebar' : 'Show sidebar', 'toggle-left')}
        className={`tb-toggle ${panels.leftOpen ? 'on' : ''}`}
        aria-pressed={panels.leftOpen}
        disabled={!panels.left}
        onClick={() => ws.toggleLeft(kind, activeId)}
      >
        <PanelLeft size={15} />
      </IconButton>
      <IconButton
        label={withKeys(panels.rightOpen ? 'Hide inspector' : 'Show inspector', 'toggle-right')}
        className={`tb-toggle ${panels.rightOpen ? 'on' : ''}`}
        aria-pressed={panels.rightOpen}
        disabled={!panels.right}
        onClick={() => ws.toggleRight(kind, activeId)}
      >
        <PanelRight size={15} />
      </IconButton>
    </span>
  )
}

async function explainFailedAutosave(tabId: string, reason: string) {
  const answer = await showDialog({
    kind: 'error',
    title: 'Couldn’t autosave',
    message: `${/[.!?…]$/.test(reason) ? reason : `${reason}.`} Writan will keep trying.`,
    buttons: [
      { label: 'Close', value: 'close' },
      { label: 'Try now', value: 'retry', primary: true },
    ],
    cancelValue: 'close',
  })
  if (answer === 'retry') retryAutosave((t) => t.id === tabId)
}

/** Where the active tab autosaves to, and how the last autosave went; clickable when saving enables autosave. */
function AutosaveChip() {
  const activeId = useWorkspace((s) => s.activeId)
  const tab = useWorkspace((s) => s.tabs.find((t) => t.id === s.activeId))
  const duplicateTab = useWorkspace((s) => {
    const cur = s.tabs.find((t) => t.id === s.activeId)
    return cur?.path ? s.tabs.some((t) => t.id !== cur.id && t.path === cur.path) : false
  })
  const autosave = useSettings((s) => s.autosave)
  const status = useAutosaveStatus((s) => s[activeId])
  // Following someone else's shared document: the file is theirs.
  const keeper = useCollab(() => keeperOf(activeId))
  // On this computer until its owner is back.
  const standing = useCollab((s) => !!s[activeId]?.keeper)
  // A picture opened out of a document saves back into it.
  const owner = useWorkspace((s) => {
    const cur = s.tabs.find((t) => t.id === s.activeId)
    return cur?.embeddedIn ? (s.tabs.find((t) => t.id === cur.embeddedIn)?.title ?? null) : null
  })
  void duplicateTab
  if (!tab) return null
  if (owner !== null) {
    return (
      <button
        type="button"
        className="autosave-chip"
        title={`Press ${keyLabel('Mod+S')} to put the picture back in “${owner}”.`}
        onClick={() => void useWorkspace.getState().save(tab.id)}
      >
        {tab.dirty ? <Save size={14} /> : <Check size={14} />}
        <span>{tab.dirty ? `Save to ${owner}` : `In ${owner}`}</span>
      </button>
    )
  }
  if (keeper !== null) {
    return (
      <span className="autosave-chip" role="status" title={standing ? `${keeper} gets everyone’s changes when they open it again. Until then this computer has them.` : `Your changes go to ${keeper} as you make them.`}>
        <Users size={14} />
        <span>{standing ? `${keeper}’s document` : `On ${keeper}’s computer`}</span>
      </span>
    )
  }

  const block = autosaveBlock(tab, autosave)
  let icon = <Save size={14} />
  let text = ''
  const old = convertedFrom(tab)
  let title = tab.path ? `Autosaves to ${displayPath(old ? newName(tab.path, old) : tab.path)}` : 'This file has not been saved yet.'
  if (block) {
    if (block.canSaveToEnable) {
      icon = <Save size={14} />
      text = 'Save to enable autosave'
      title = `${block.message} Click or press ${keyLabel('Mod+S')} to save.`
      return (
        <button
          type="button"
          className="autosave-chip"
          title={title}
          onClick={() => void useWorkspace.getState().save(tab.id)}
        >
          {icon}
          <span>{text}</span>
        </button>
      )
    }
    icon = <SaveOff size={14} />
    text = 'Not autosaved'
    title = `${block.message} Save with ${keyLabel('Mod+S')}.`
  } else if (status?.state === 'error' && tab.dirty) {
    // A button, since macOS shows no tooltip here: clicking says why.
    const reason = status.message || 'The file couldn’t be written.'
    return (
      <button type="button" className="autosave-chip error" title={reason} onClick={() => void explainFailedAutosave(tab.id, reason)}>
        <CircleAlert size={14} />
        <span>Couldn’t autosave. Will try again</span>
      </button>
    )
  } else if (status?.state === 'conflict' && tab.dirty) {
    // Save finds the same conflict and asks which version to keep.
    return (
      <button type="button" className="autosave-chip error" title={status.message} onClick={() => void useWorkspace.getState().save(tab.id)}>
        <CircleAlert size={14} />
        <span>Not saved. Choose a version</span>
      </button>
    )
  } else if (status?.state === 'saving') {
    text = 'Saving…'
  } else if (status?.state === 'saved' && !tab.dirty) {
    icon = <Check size={14} />
    text = 'Saved'
  }
  return (
    <span className="autosave-chip" role="status" title={title}>
      {icon}
      {text && <span>{text}</span>}
    </span>
  )
}
