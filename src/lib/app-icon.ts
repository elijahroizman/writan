import { LOGO_PATHS, LOGO_SHADES } from './logo'
import type { AppIcon } from '../state/settings'
import { useSettings } from '../state/settings'
import { isDevCopy, isMac, isTauri } from './platform'
import { DEV_THEME, themeVars } from './themeRuntime'

/** The theme's logo colors, or null when the bundled icons have them. */
function themeShades(variant: AppIcon) {
  const style = getComputedStyle(document.documentElement)
  const shades = Object.fromEntries(Object.entries(LOGO_SHADES).map(([key, [name]]) => [key, style.getPropertyValue(name).trim()])) as Record<keyof typeof LOGO_SHADES, string>
  // Writan Dev's bundled icon, a dark one, has its own theme's.
  if (isDevCopy && variant === 'dark' && (['light', 'dark'] as const).some((mode) => themeVars(DEV_THEME, mode)['--logo-front'] === shades.front)) return null
  return shades.front ? shades : null
}

/**
 * The icon in the theme's colors, as a base64 PNG laid out like the bundled ones on a 512 px
 * canvas: on a Mac the tile inset for the macOS icon grid with a soft shadow under it, elsewhere
 * the tile filling the canvas (assets/app-icon-full.svg).
 */
async function drawIcon(variant: AppIcon, c: NonNullable<ReturnType<typeof themeShades>>): Promise<string> {
  const look = {
    dark: { tile: '#1C1C1C', left: c.left, right: c.right, front: c.front, back: c.back, ring: 'stroke="#FFFFFF" stroke-opacity="0.12"' },
    blue: { tile: c.front, left: '#FFFFFF', right: c.paleRight, front: c.paleFront, back: c.paleBack, ring: '' },
    light: { tile: '#F5F5F7', left: c.left, right: c.right, front: c.front, back: c.back, ring: 'stroke="#CFCFD4" stroke-width="2"' },
  }[variant]
  const sheet = (d: string, color: string, width: number) => `<path d="${d}" fill="${color}" stroke="${color}" stroke-width="${width}"/>`
  // The tile's size and place on the canvas.
  const [at, side] = isMac ? [50, 412] : [16, 480]
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${side}" height="${side}" viewBox="0 0 200 200">
<rect x="0.5" y="0.5" width="199" height="199" rx="43.5" fill="${look.tile}" ${look.ring}/>
<g transform="translate(100 102) scale(1.12) translate(-100 -102)" stroke-linejoin="round">
${sheet(LOGO_PATHS.left, look.left, 4)}${sheet(LOGO_PATHS.right, look.right, 4)}${sheet(LOGO_PATHS.gap, look.tile, 9)}${sheet(LOGO_PATHS.front, look.front, 3)}${sheet(LOGO_PATHS.back, look.back, 3)}
</g></svg>`
  const url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }))
  try {
    const image = new Image()
    image.src = url
    await image.decode()
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 512
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('No canvas')
    if (isMac) {
      ctx.shadowColor = 'rgba(0, 0, 0, 0.3)'
      ctx.shadowBlur = 24
      ctx.shadowOffsetY = 8
    }
    ctx.drawImage(image, at, at, side, side)
    return canvas.toDataURL('image/png').slice('data:image/png;base64,'.length)
  } finally {
    URL.revokeObjectURL(url)
  }
}

/**
 * Applies the saved icon at startup and whenever the choice changes. The theme colors it: the
 * choice picks the tile, and a theme whose accent isn't the brand's blue tints the sheets.
 */
export function startAppIcon() {
  if (!isTauri) return
  // Keep quick successive changes in order, including while the native API loads.
  let pending = Promise.resolve()
  let shown = ''
  const apply = () => {
    const variant = useSettings.getState().appIcon
    const shades = themeShades(variant)
    const key = `${variant} ${shades ? Object.values(shades).join(' ') : ''}`
    if (key === shown) return
    shown = key
    pending = pending
      .then(async () => {
        const pngBase64 = shades ? await drawIcon(variant, shades) : undefined
        const { invoke } = await import('@tauri-apps/api/core')
        await invoke('set_app_icon', { variant, pngBase64 })
      })
      .catch((err) => console.warn('App icon', err))
  }
  // Not during startup: drawing a tinted icon can wait until the app is idle.
  if ('requestIdleCallback' in window) requestIdleCallback(apply, { timeout: 2000 })
  else setTimeout(apply, 500)
  // The theme's colors are custom properties on <html>; wait for a burst of changes (the theme
  // editor's preview) to settle before drawing.
  let timer: ReturnType<typeof setTimeout> | undefined
  const observer = new MutationObserver(() => {
    clearTimeout(timer)
    timer = setTimeout(apply, 300)
  })
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ['style', 'data-theme'] })
  const stop = useSettings.subscribe((s, prev) => {
    if (s.appIcon !== prev.appIcon) apply()
  })
  return () => {
    observer.disconnect()
    stop()
  }
}
