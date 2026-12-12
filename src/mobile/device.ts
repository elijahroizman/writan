import { Capacitor, registerPlugin, type PluginListenerHandle } from '@capacitor/core'

export const device = registerPlugin<{
  updateDock(options: { page?: string; accent?: number[]; dark?: boolean }): Promise<{ native: boolean }>
  addListener(name: 'dockTap', fn: (action: { name: string }) => void): Promise<PluginListenerHandle>
  check(options: { words: string[] }): Promise<{ words: string[] }>
  suggest(options: { word: string }): Promise<{ words: string[] }>
  learn(options: { word: string }): Promise<void>
  pairingKey(): Promise<{ key: string }>
}>('WritanDevice')

export const nativeSpelling =
  Capacitor.getPlatform() === 'ios'
    ? {
        check: async (words: string[]) => (await device.check({ words })).words,
        suggest: async (word: string) => (await device.suggest({ word })).words,
        learn: (word: string) => device.learn({ word }),
      }
    : null

export async function pairingKey() {
  const { key } = await device.pairingKey()
  return Uint8Array.from(atob(key), (c) => c.charCodeAt(0))
}
