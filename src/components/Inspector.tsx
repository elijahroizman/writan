import type { MouseEvent, ReactNode } from 'react'
import { createContext, useEffect, useMemo, useRef, useState } from 'react'
import { menuTaken } from '../lib/webMenu'
import { inspectorBlocks, isDefaultSidebar, sidebarKind, sidebarOf, useSettings, useTabbedSidebars, type InspectorTabId, type SidebarKind } from '../state/settings'
import { useWorkspace } from '../state/workspace'
import { PopoverMenu } from './ui'

interface Offered {
  id: string
  name: string
}

/** The tab an inspector is on, and where its tabs go: over the blocks, so they stay when those scroll. */
export const InspectorTabs = createContext<{
  tab: InspectorTabId
  setTab: (tab: InspectorTabId) => void
  slot: HTMLElement | null
  /** Opens its menu of blocks at a place on the screen. */
  openMenu: (at: { x: number; y: number }) => void
  /** The blocks that would show now if none were hidden, for its menu. */
  offered: { current: readonly Offered[] }
}>({ tab: 'edit', setTab: () => {}, slot: null, openMenu: () => {}, offered: { current: [] } })

/** The inspector's column. Right-clicking it, even with every block hidden, picks which blocks it shows. */
export function Inspector({ docKind, children }: { docKind: string; children: ReactNode }) {
  const kind = sidebarKind(docKind)
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const [tab, setTab] = useState<InspectorTabId>('edit')
  const [slot, setSlot] = useState<HTMLElement | null>(null)
  const scroll = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (scroll.current) scroll.current.scrollTop = 0
  }, [tab])
  const offered = useRef<readonly Offered[]>([])
  const tabs = useMemo(() => ({ tab, setTab, slot, offered, openMenu: setMenu }), [tab, slot])
  const openMenu = (e: MouseEvent) => {
    // React also passes on clicks in dialogs and menus that a block opened.
    if (!kind || !(e.currentTarget.contains(e.target as Node) || slot?.contains(e.target as Node)) || menuTaken(e.nativeEvent)) return
    e.preventDefault()
    setMenu({ x: e.clientX, y: e.clientY })
  }
  return (
    <InspectorTabs.Provider value={tabs}>
      <div ref={setSlot} />
      <div
        ref={scroll}
        className="sidebar-scroll"
        data-editor={docKind}
        onContextMenu={openMenu}
      >
        {children}
      </div>
      {kind && menu && <BlocksMenu kind={kind} offered={offered.current} anchor={menu} onClose={() => setMenu(null)} />}
    </InspectorTabs.Provider>
  )
}

/** The inspector's blocks. With tabs, only those for what's selected: the ones that show, then the ones that are hidden. */
function BlocksMenu({ kind, offered, anchor, onClose }: { kind: SidebarKind; offered: readonly Offered[]; anchor: { x: number; y: number }; onClose: () => void }) {
  const config = useSettings((s) => sidebarOf(s, kind))
  const defs = inspectorBlocks(kind, useTabbedSidebars())
  // A shortcut can go to another tab while it's open.
  useEffect(() => useWorkspace.subscribe((now, before) => now.activeId !== before.activeId && onClose()), [onClose])
  const { showBlock, resetSidebar, setOpen } = useSettings.getState()
  // As they were when it opened, so none moves from under the pointer.
  const [groups] = useState(() =>
    defs.some((b) => b.tab)
      ? [
          { heading: 'Shown', blocks: offered.filter(({ id }) => !config.hidden.includes(id)) },
          { heading: 'Hidden', blocks: offered.filter(({ id }) => config.hidden.includes(id)) },
        ]
      : [{ heading: 'Show in inspector', blocks: config.order.map((id) => ({ id, name: defs.find((b) => b.id === id)?.label ?? id })) }],
  )
  return (
    <PopoverMenu
      anchor={anchor}
      onClose={onClose}
      items={[
        ...groups.flatMap(({ heading, blocks }) =>
          blocks.map(({ id, name }, i) => {
            const checked = !config.hidden.includes(id)
            return {
              label: name,
              heading: i ? undefined : heading,
              checked,
              onSelect: () => showBlock(kind, id, !checked),
            }
          }),
        ),
        { label: 'Reset to default', separatorBefore: true, disabled: isDefaultSidebar(defs, config), onSelect: () => resetSidebar(kind) },
        { label: 'Reorder…', onSelect: () => setOpen(true, 'sidebars') },
      ]}
    />
  )
}
