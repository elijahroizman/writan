// The Omarchy theme: on Omarchy, Writan takes the palette of the Omarchy theme in use, its font and
// Hyprland's corners, as T3 Code and Omarchy's other apps do. The app reads `colors.toml` from
// Omarchy's current-theme folder (src-tauri/src/omarchy.rs) and reads it again on every switch.
// On any other system there's no palette, and no Omarchy theme. This loads only when there is one.
//
// Keys and fallbacks follow Omarchy's own resolver, `omarchy-theme-color`, and the colors each
// role takes follow Omarchy's T3 Code template, `default/themed/t3code.json.tpl`.

import type { Appearance, RoleColors, ThemeDef } from './themeRuntime'
import { otherTone, PRESET_THEMES, rgb, toHex6 } from './themeRuntime'

export const OMARCHY_THEME_ID = 'omarchy'

/** What the app reads (src-tauri/src/omarchy.rs). */
export interface OmarchyPalette {
  colors: Record<string, string>
  light_mode_file: boolean
  radius: number | null
}

/** Canonical names first, then the older names themes may still use. */
const ALIASES: Record<string, string[]> = {
  background: ['background', 'bg', 'color0'],
  foreground: ['foreground', 'fg', 'color7'],
  dark_background: ['dark_background', 'dark_bg'],
  dark_foreground: ['dark_foreground', 'dark_fg', 'color8'],
  accent: ['accent', 'color4', 'blue'],
  muted: ['muted', 'color8', 'dark_foreground', 'dark_fg'],
  selection: ['selection', 'selection_background', 'color8'],
  red: ['red', 'color1'],
  green: ['green', 'color2'],
}

function pick(colors: Record<string, string>, key: string): string | null {
  for (const name of ALIASES[key] ?? [key]) {
    const hex = colors[name] && toHex6(colors[name])
    if (hex) return hex
  }
  return null
}

/** `share` of `b` over `a`, as Omarchy's `{{ mix a b share }}`. */
function mix(a: string, b: string, share: number) {
  const x = rgb(a)
  const y = rgb(b)
  return `#${x.map((v, i) => Math.round(v * (1 - share) + y[i] * share).toString(16).padStart(2, '0')).join('')}`
}

/** The `mode` key, then the older `theme_type`, then a light.mode file, then the background's lightness. */
function modeOf(palette: OmarchyPalette, background: string): Appearance {
  const said = (palette.colors.mode ?? palette.colors.theme_type)?.toLowerCase()
  if (said === 'light' || said === 'dark') return said
  if (palette.light_mode_file) return 'light'
  return rgb(background).reduce((a, b) => a + b, 0) > 382 ? 'light' : 'dark'
}

/**
 * Omarchy's look: the monospace font Omarchy sets for everything, and Hyprland's corners. Square
 * corners are forced everywhere but on documents, since many controls are rounded at fixed sizes.
 */
function chromeCss(radius: number | null): string {
  const css = [':root { --font-ui: monospace, monospace; }']
  if (radius === null) return css[0]
  css.push(`:root { --radius: ${radius}px; --radius-sm: ${Math.min(radius, 7)}px; --radius-panel: ${radius}px; }`)
  if (radius === 0) css.push('body *:not(.canvas *), body *:not(.canvas *)::before, body *:not(.canvas *)::after { border-radius: 0 !important; }')
  return css.join('\n')
}

/** The Omarchy theme from its palette, or null when the palette has no background or text color. */
export function omarchyTheme(palette: OmarchyPalette): ThemeDef | null {
  const c = palette.colors
  const background = pick(c, 'background')
  const foreground = pick(c, 'foreground')
  if (!background || !foreground) return null
  const mode = modeOf(palette, background)
  const accent = pick(c, 'accent') ?? PRESET_THEMES[0].accent
  const on = (share: number) => mix(background, foreground, share)
  const roles: RoleColors = {
    panel: background,
    canvas: background,
    raised: on(0.04),
    field: on(0.08),
    fieldHover: on(0.12),
    fg: foreground,
    line: on(0.12),
    lineSoft: on(0.08),
    accent,
    focusStrong: accent,
  }
  const optional: [keyof RoleColors, string][] = [
    ['chrome', 'dark_background'],
    ['fgMuted', 'dark_foreground'],
    ['fgFaint', 'muted'],
    ['scrollbar', 'muted'],
    ['accentSoft', 'selection'],
    ['danger', 'red'],
    ['menuDanger', 'red'],
    ['success', 'green'],
    ['mdCodeBg', 'dark_background'],
  ]
  for (const [role, key] of optional) {
    const hex = pick(c, key)
    if (hex) roles[role] = hex
  }
  // The other appearance gets a tone in the background's hue, as a T3 Code theme with one does.
  const other = otherTone(background, mode)
  return {
    id: OMARCHY_THEME_ID,
    name: 'Omarchy',
    accent,
    light: mode === 'light' ? background : other,
    dark: mode === 'dark' ? background : other,
    variants: { [mode]: roles },
    css: chromeCss(palette.radius),
    omarchy: true,
  }
}
