// A right-click menu that code outside React can open (spelling in CodeMirror and in text
// fields). components/FloatingMenu.tsx draws it.

import { create } from 'zustand'
import type { MenuEntry } from '../components/ui'

export interface FloatingMenu {
  x: number
  y: number
  align?: 'end'
  items: MenuEntry[]
}

export const useFloatingMenu = create<{ menu: FloatingMenu | null }>(() => ({ menu: null }))

export function showFloatingMenu(menu: FloatingMenu | null) {
  useFloatingMenu.setState({ menu })
}
