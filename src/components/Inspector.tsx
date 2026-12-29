import type { ReactNode } from 'react'
import { useEffect, useState } from 'react'
import { menuTaken } from '../lib/webMenu'
import { INSPECTOR_BLOCKS, isDefaultSidebar, sidebarKind, useSettings, type SidebarKind } from '../state/settings'
import { useWorkspace } from '../state/workspace'
import { PopoverMenu } from './ui'

/** The inspector's column. Right-clicking it, even with every block hidden, picks which blocks it shows. */
export function Inspector({ docKind, children }: { docKind: string; children: ReactNode }) {
  const kind = sidebarKind(docKind)
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  return (
    <>
      <div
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
      {kind && menu && <BlocksMenu kind={kind} anchor={menu} onClose={() => setMenu(null)} />}
    </>
  )
}

function BlocksMenu({ kind, anchor, onClose }: { kind: SidebarKind; anchor: { x: number; y: number }; onClose: () => void }) {
  const config = useSettings((s) => s.sidebars[kind])
  // A shortcut can go to another tab while it's open.
  useEffect(() => useWorkspace.subscribe((now, before) => now.activeId !== before.activeId && onClose()), [onClose])
  const { showBlock, resetSidebar, setOpen } = useSettings.getState()
  return (
    <PopoverMenu
      anchor={anchor}
      onClose={onClose}
      items={[
        ...config.order.map((id, i) => {
          const checked = !config.hidden.includes(id)
          return {
            label: INSPECTOR_BLOCKS[kind].find((b) => b.id === id)?.label ?? id,
            heading: i ? undefined : 'Show in inspector',
            checked,
            onSelect: () => showBlock(kind, id, !checked),
          }
        }),
        { label: 'Reset to default', separatorBefore: true, disabled: isDefaultSidebar(kind, config), onSelect: () => resetSidebar(kind) },
        { label: 'Reorder…', onSelect: () => setOpen(true, 'sidebars') },
      ]}
    />
  )
}
