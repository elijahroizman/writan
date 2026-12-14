import { showFloatingMenu, useFloatingMenu } from '../lib/floatingMenu'
import { PopoverMenu } from './ui'

const close = () => showFloatingMenu(null)

/** The menu `showFloatingMenu` opens. */
export function FloatingMenuHost() {
  const menu = useFloatingMenu((s) => s.menu)
  if (!menu) return null
  // The menu itself is the anchor: it stays the same object while the menu is open.
  return <PopoverMenu anchor={menu} items={menu.items} onClose={close} />
}
