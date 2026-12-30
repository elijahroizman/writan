import type { ReactNode } from 'react'
import { createContext, useEffect, useMemo, useRef, useState } from 'react'
import { menuTaken } from '../lib/webMenu'
import { INSPECTOR_BLOCKS, INSPECTOR_TABS, isDefaultSidebar, sidebarKind, useSettings, type InspectorTabId, type SidebarKind } from '../state/settings'
import { useWorkspace } from '../state/workspace'
import { PopoverMenu } from './ui'

/** The tab an inspector is on, and where its tabs go: over the blocks, so they stay when those scroll. */
export const InspectorTabs = createContext<{ tab: InspectorTabId; setTab: (tab: InspectorTabId) => void; slot: HTMLElement | null }>({ tab: 'main', setTab: () => {}, slot: null })

/** The inspector's column. Right-clicking it, even with every block hidden, picks which blocks it shows. */
export function Inspector({ docKind, children }: { docKind: string; children: ReactNode }) {
  const kind = sidebarKind(docKind)
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  const [tab, setTab] = useState<InspectorTabId>('main')
  const [slot, setSlot] = useState<HTMLElement | null>(null)
  const scroll = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (scroll.current) scroll.current.scrollTop = 0
  }, [tab])
  const tabs = useMemo(() => ({ tab, setTab, slot }), [tab, slot])
  return (
    <InspectorTabs.Provider value={tabs}>
      <div ref={setSlot} />
      <div
        ref={scroll}
        className="sidebar-scroll"
        data-editor={docKind}
        onContextMenu={(e) => {
          // React also passes on clicks in dialogs and menus that a block opened.
          if (!kind || !e.currentTarget.contains(e.target as Node) || menuTaken(e.nativeEvent)) return
          e.preventDefault()
          setMenu({ x: e.clientX, y: e.clientY })
        }}
      >
        {children}
      </div>
      {kind && menu && <BlocksMenu kind={kind} tab={tab} anchor={menu} onClose={() => setMenu(null)} />}
    </InspectorTabs.Provider>
  )
}

function BlocksMenu({ kind, tab, anchor, onClose }: { kind: SidebarKind; tab: InspectorTabId; anchor: { x: number; y: number }; onClose: () => void }) {
  const config = useSettings((s) => s.sidebars[kind])
  // A shortcut can go to another tab while it's open.
  useEffect(() => useWorkspace.subscribe((now, before) => now.activeId !== before.activeId && onClose()), [onClose])
  const { showBlock, resetSidebar, setOpen } = useSettings.getState()
  const about = (id: string) => INSPECTOR_BLOCKS[kind].find((b) => b.id === id)
  const name = INSPECTOR_TABS[kind]?.find((t) => t.value === tab)?.label
  const here = config.order.filter((id) => (about(id)?.tab ?? 'main') === tab)
  return (
    <PopoverMenu
      anchor={anchor}
      onClose={onClose}
      items={[
        // Those that are always there first, then those that come with what's selected.
        ...[here.filter((id) => !about(id)?.when), here.filter((id) => about(id)?.when)].flatMap((ids, group) => ids.map((id, i) => {
          const checked = !config.hidden.includes(id)
          return {
            label: about(id)?.label ?? id,
            heading: i ? undefined : group ? 'When selected' : name ? `Show in ${name}` : 'Show in inspector',
            checked,
            onSelect: () => showBlock(kind, id, !checked),
          }
        })),
        { label: 'Reset to default', separatorBefore: true, disabled: isDefaultSidebar(kind, config), onSelect: () => resetSidebar(kind) },
        { label: 'Reorder…', onSelect: () => setOpen(true, 'sidebars') },
      ]}
    />
  )
}
