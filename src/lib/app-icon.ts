import type { AppIcon } from '../state/settings'
import { useSettings } from '../state/settings'
import { isMobile, isTauri } from './platform'

/** Applies the saved icon at startup and whenever the choice changes. */
export function startAppIcon() {
  // A phone or tablet changes its icon through the system (alternate icons), which comes later.
  if (!isTauri || isMobile) return
  // Keep quick successive choices in order, including while the native API loads.
  let pending = Promise.resolve()
  const apply = (variant: AppIcon) => {
    pending = pending.then(async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      await invoke('set_app_icon', { variant })
    }).catch((err) => console.warn('App icon', err))
  }
  apply(useSettings.getState().appIcon)
  return useSettings.subscribe((s, prev) => {
    if (s.appIcon !== prev.appIcon) apply(s.appIcon)
  })
}
