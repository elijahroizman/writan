import { create } from 'zustand'

/** Which tab the rendering-report dialog is inspecting; null closes it. */
export const useRenderReport = create<{ tabId: string | null; open(tabId: string): void; close(): void }>((set) => ({
  tabId: null,
  open: (tabId) => set({ tabId }),
  close: () => set({ tabId: null }),
}))
