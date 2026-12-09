// Color themes. A theme is an accent plus two tones: one tints the light appearance and one the
// dark. The surfaces, borders and text of each appearance are worked out from its tone (a fixed
// ladder of lightnesses, so text stays readable whatever color the user picks), and the accent
// replaces the app's blue. The default theme sets nothing and keeps the colors in app.css.
//
// On top of that, a theme can set any color role itself for one appearance (`variants`), and
// carry its own CSS (lib/themeCss.ts). Themes are saved in this browser (custom), or come from
// the themes folder, where people and their agents publish them (state/appearance.ts).

import type { Appearance, Role, RoleColors, ThemeDef } from './themeRuntime'
import { DEFAULT_THEME_ID, hsl, isColor, PRESET_THEMES, rgb, ROLE_KEYS, ROLES, THEME_CSS_MAX_LENGTH, toHex6, toHsl } from './themeRuntime'

// What the app needs at startup lives in lib/themeRuntime.ts; it's re-exported for everything else.
export type { Appearance, Role, RoleColors, RoleDef, ThemeDef } from './themeRuntime'
export { DEFAULT_THEME_ID, isColor, isHex, isThemeId, orbBackground, PRESET_THEMES, ROLE_KEYS, ROLES, THEME_CSS_MAX_LENGTH, themeVars, toHex6 } from './themeRuntime'

const isRole = (key: string): key is Role => (ROLE_KEYS as readonly string[]).includes(key)

/** A tone for the other appearance, in the same hue, for a theme that gives only one. */
export function otherTone(tone: string, mode: Appearance): string {
  const [h, s] = toHsl(tone)
  return mode === 'dark' ? hsl(h, Math.min(0.75, s + 0.15), 0.88) : hsl(h, Math.min(0.5, s * 0.6), 0.13)
}

// ── Theme files: what's exported, imported, and published in the themes folder

/** A theme as a file: what Export saves, and what the themes folder holds. */
export interface ThemeFile {
  version: 1
  name: string
  accent: string
  light: string
  dark: string
  variants?: Partial<Record<Appearance, RoleColors>>
  css?: string
}

export function themeFile(theme: ThemeDef): ThemeFile {
  const variants: Partial<Record<Appearance, RoleColors>> = {}
  for (const mode of ['light', 'dark'] as const) {
    const colors = theme.variants?.[mode]
    if (colors && Object.keys(colors).length) variants[mode] = { ...colors }
  }
  return {
    version: 1,
    name: theme.name,
    accent: theme.accent,
    light: theme.light,
    dark: theme.dark,
    ...(Object.keys(variants).length ? { variants } : {}),
    ...(theme.css?.trim() ? { css: theme.css } : {}),
  }
}

export class ThemeFileError extends Error {}

/** T3 Code's color roles that mean the same as one of Writan's. */
const T3_ROLES: Record<string, Role> = {
  // T3 Code's canvas is its main background, which in Writan is the panel documents sit in.
  canvas: 'panel',
  chrome: 'chrome',
  toolbar: 'chrome',
  surfaceRaised: 'raised',
  surfaceOverlay: 'raised',
  text: 'fg',
  textMuted: 'fgMuted',
  mutedForeground: 'fgMuted',
  placeholder: 'fgFaint',
  border: 'line',
  input: 'field',
  accent: 'accent',
  accentForeground: 'accentFg',
  focus: 'focusStrong',
  error: 'danger',
  codeBackground: 'mdCodeBg',
  codeForeground: 'mdCode',
}

/**
 * VS Code's colors, first match wins, for each of Writan's roles. The editor's background is
 * Writan's panel: documents, sidebars and the open tab share it. VS Code's borders and hover fills
 * are left out; Writan's own see-through ones suit its blocks better.
 */
const VSCODE_ROLES: [Role, string[]][] = [
  ['panel', ['editor.background']],
  ['chrome', ['titleBar.activeBackground', 'editorGroupHeader.tabsBackground', 'activityBar.background']],
  ['raised', ['editorWidget.background', 'menu.background', 'quickInput.background', 'dropdown.background']],
  ['field', ['input.background', 'dropdown.background']],
  ['fg', ['editor.foreground', 'foreground', 'sideBar.foreground']],
  ['fgMuted', ['descriptionForeground', 'tab.inactiveForeground', 'sideBarSectionHeader.foreground']],
  ['fgFaint', ['input.placeholderForeground', 'editorLineNumber.foreground']],
  ['scrollbar', ['scrollbarSlider.background']],
  ['accentSoft', ['list.activeSelectionBackground', 'editor.selectionBackground']],
  ['danger', ['editorError.foreground', 'errorForeground']],
  ['success', ['testing.iconPassed', 'gitDecoration.addedResourceForeground']],
  ['mdCodeBg', ['textCodeBlock.background']],
]

/**
 * Where a VS Code theme keeps its accent, in order. Many color their buttons gray, so the first
 * one with some color in it wins, and the first one at all when none has.
 */
const VSCODE_ACCENTS = [
  'activityBarBadge.background',
  'button.background',
  'focusBorder',
  'textLink.foreground',
  'progressBar.background',
  'tab.activeBorder',
  'badge.background',
  'statusBarItem.remoteBackground',
]

function vscodeAccent(colors: Record<string, unknown>): string | null {
  const found = VSCODE_ACCENTS.map((key) => colors[key])
    .filter((v): v is string => typeof v === 'string' && /^#[0-9a-f]{6}([0-9a-f]{2})?$/i.test(v.trim()) && (v.trim().length === 7 || parseInt(v.trim().slice(7), 16) >= 128))
    .map((v) => v.trim().slice(0, 7).toLowerCase())
  return found.find((hex) => toHsl(hex)[1] >= 0.3 && toHsl(hex)[2] >= 0.2 && toHsl(hex)[2] <= 0.85) ?? found[0] ?? null
}

/** `#rrggbbaa` and `#rgba` as rgba(), which every engine reads; other colors as they are. */
function vscodeColor(value: unknown): string | null {
  if (typeof value !== 'string') return null
  const v = value.trim()
  const long = /^#([0-9a-f]{6})([0-9a-f]{2})$/i.exec(v)
  if (long) {
    const [r, g, b] = rgb(`#${long[1]}`)
    return `rgba(${r}, ${g}, ${b}, ${Math.round((parseInt(long[2], 16) / 255) * 100) / 100})`
  }
  if (/^#[0-9a-f]{4}$/i.test(v)) return vscodeColor(`#${[...v.slice(1)].map((c) => c + c).join('')}`)
  return isColor(v) ? v : null
}

function roleColors(value: unknown, what: string): RoleColors {
  if (value === undefined) return {}
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new ThemeFileError(`${what} should be an object of colors.`)
  const out: RoleColors = {}
  for (const [key, color] of Object.entries(value)) {
    if (!isRole(key)) throw new ThemeFileError(`${what}: Writan has no color “${key}”. The colors are ${ROLE_KEYS.join(', ')}.`)
    if (!isColor(color)) throw new ThemeFileError(`${what}.${key}: “${String(color)}” isn’t a color. Use hex like "#1f4e79", or rgb() or hsl().`)
    out[key] = (color as string).trim()
  }
  return out
}

function name(value: unknown, fallback: string) {
  const n = typeof value === 'string' ? value.trim().slice(0, 48) : ''
  return n || fallback
}

function hex6(value: unknown, what: string): string {
  const h = typeof value === 'string' ? toHex6(value) : null
  if (!h) throw new ThemeFileError(`${what} should be a hex color like "#4f8cff".`)
  return h
}

function cssOf(value: unknown): string | undefined {
  if (value === undefined || value === null || value === '') return undefined
  if (typeof value !== 'string') throw new ThemeFileError('css should be a string.')
  if (value.length > THEME_CSS_MAX_LENGTH) throw new ThemeFileError(`css is longer than ${THEME_CSS_MAX_LENGTH} characters.`)
  return value
}

/**
 * Reads a theme from JSON: Writan's own files, T3 Code's (an appearance, a canvas and an accent),
 * or a VS Code color theme. `fallbackName` names one without a name (a file's name).
 */
export function parseThemeFile(text: string | unknown, fallbackName = 'Imported theme'): Omit<ThemeDef, 'id'> {
  let data: unknown = text
  if (typeof text === 'string') {
    try {
      // VS Code themes often have comments and trailing commas.
      data = JSON.parse(text)
    } catch {
      try {
        data = JSON.parse(stripJsonComments(text))
      } catch {
        throw new ThemeFileError('That isn’t JSON.')
      }
    }
  }
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw new ThemeFileError('A theme file is a JSON object.')
  const d = data as Record<string, unknown>

  // Writan's own.
  if (d.light !== undefined || d.dark !== undefined) {
    const accent = hex6(d.accent, 'accent')
    const light = d.light === undefined ? undefined : hex6(d.light, 'light')
    const dark = d.dark === undefined ? undefined : hex6(d.dark, 'dark')
    const v = d.variants
    if (v !== undefined && (!v || typeof v !== 'object' || Array.isArray(v))) throw new ThemeFileError('variants should be an object with light and dark.')
    const variants = { light: roleColors((v as Record<string, unknown> | undefined)?.light, 'variants.light'), dark: roleColors((v as Record<string, unknown> | undefined)?.dark, 'variants.dark') }
    return tidy({
      name: name(d.name, fallbackName),
      accent,
      light: light ?? otherTone(dark as string, 'dark'),
      dark: dark ?? otherTone(light as string, 'light'),
      variants,
      css: cssOf(d.css),
    })
  }

  // VS Code: colors keyed like "editor.background".
  const colors = d.colors
  if (colors && typeof colors === 'object' && !Array.isArray(colors) && Object.keys(colors).some((k) => k.includes('.'))) {
    const c = colors as Record<string, unknown>
    const type = typeof d.type === 'string' ? d.type.toLowerCase() : ''
    const mode: Appearance = type.includes('light') ? 'light' : type.includes('dark') || type.includes('black') ? 'dark' : guessMode(c)
    const mapped: RoleColors = {}
    for (const [role, keys] of VSCODE_ROLES) {
      for (const key of keys) {
        const color = vscodeColor(c[key])
        if (color) {
          mapped[role] = color
          break
        }
      }
    }
    const tone = (mapped.panel && toHex6(mapped.panel)) || (mode === 'dark' ? '#1e1e1e' : '#f3f3f3')
    const accent = vscodeAccent(c) || PRESET_THEMES[0].accent
    return tidy({
      name: name(d.name, fallbackName),
      accent,
      light: mode === 'light' ? tone : otherTone(tone, 'dark'),
      dark: mode === 'dark' ? tone : otherTone(tone, 'light'),
      variants: { [mode]: mapped },
    })
  }

  // T3 Code: one appearance, a canvas and an accent, and its own color roles.
  if (d.appearance === 'light' || d.appearance === 'dark') {
    const mode = d.appearance
    const t3 = (value: unknown): RoleColors => {
      const out: RoleColors = {}
      if (!value || typeof value !== 'object') return out
      for (const [key, color] of Object.entries(value)) {
        const role = T3_ROLES[key]
        if (role && isColor(color) && !out[role]) out[role] = (color as string).trim()
      }
      return out
    }
    const own = t3(d.colors)
    // T3 Code allows a theme of CSS or a few colors alone; Writan's own colors fill in the rest.
    const given = (typeof d.canvas === 'string' && toHex6(d.canvas)) || (own.panel && toHex6(own.panel))
    const canvas = given || (mode === 'dark' ? PRESET_THEMES[0].dark : PRESET_THEMES[0].light)
    const accent = (typeof d.accent === 'string' && toHex6(d.accent)) || (own.accent && toHex6(own.accent)) || PRESET_THEMES[0].accent
    const vs = (d.variants ?? {}) as Record<string, unknown>
    const other: Appearance = mode === 'dark' ? 'light' : 'dark'
    const otherColors = t3(vs[other])
    const otherCanvas = otherColors.panel && toHex6(otherColors.panel)
    return tidy({
      name: name(d.name, fallbackName),
      accent,
      light: mode === 'light' ? canvas : (otherCanvas ?? (given ? otherTone(canvas, 'dark') : PRESET_THEMES[0].light)),
      dark: mode === 'dark' ? canvas : (otherCanvas ?? (given ? otherTone(canvas, 'light') : PRESET_THEMES[0].dark)),
      variants: { [mode]: { ...(given ? { panel: given } : {}), ...own, ...t3(vs[mode]) }, [other]: otherColors },
      css: cssOf(d.css),
    })
  }

  throw new ThemeFileError('This isn’t a Writan, T3 Code or VS Code theme. A Writan theme has accent, light and dark colors.')
}

/** Drops empty variants and css. */
function tidy(theme: Omit<ThemeDef, 'id'>): Omit<ThemeDef, 'id'> {
  const variants: Partial<Record<Appearance, RoleColors>> = {}
  for (const mode of ['light', 'dark'] as const) if (theme.variants?.[mode] && Object.keys(theme.variants[mode]).length) variants[mode] = theme.variants[mode]
  const out: Omit<ThemeDef, 'id'> = { name: theme.name, accent: theme.accent, light: theme.light, dark: theme.dark }
  if (Object.keys(variants).length) out.variants = variants
  if (theme.css?.trim()) out.css = theme.css
  return out
}

/** Whether a VS Code theme without a type is dark, from its editor background. */
function guessMode(colors: Record<string, unknown>): Appearance {
  const bg = typeof colors['editor.background'] === 'string' ? toHex6((colors['editor.background'] as string).slice(0, 7)) : null
  if (!bg) return 'dark'
  return toHsl(bg)[2] < 0.5 ? 'dark' : 'light'
}

/** JSON with // and /* comments and trailing commas, as VS Code writes it, made plain. */
export function stripJsonComments(text: string): string {
  let out = ''
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    if (c === '"') {
      const start = i
      for (i++; i < text.length && text[i] !== '"'; i++) if (text[i] === '\\') i++
      out += text.slice(start, i + 1)
    } else if (c === '/' && text[i + 1] === '/') {
      while (i < text.length && text[i] !== '\n') i++
      out += '\n'
    } else if (c === '/' && text[i + 1] === '*') {
      i = text.indexOf('*/', i + 2)
      if (i === -1) break
      i++
    } else out += c
  }
  return out.replace(/,(\s*[}\]])/g, '$1')
}

// ── For agents and theme authors

/**
 * Selectors theme CSS can rely on. Other class names can change between releases.
 * `tests/stress/ui/themes.mjs` fails when one of these leaves the app.
 */
export const THEME_CSS_HOOKS = [
  { selector: '.app', styles: 'the whole window' },
  { selector: '.titlebar', styles: 'title bar with the tabs' },
  { selector: '.tab', styles: 'a tab; .tab.active is the one you’re on' },
  { selector: '.home', styles: 'Home, the start page' },
  { selector: '.workbench', styles: 'an open document: sidebar, page and inspector' },
  { selector: '.pane.left', styles: 'left sidebar (slides, outline, pages)' },
  { selector: '.pane.right', styles: 'right sidebar, the inspector' },
  { selector: '.canvas', styles: 'the area behind a document’s pages' },
  { selector: '.explorer', styles: 'folder sidebar' },
  { selector: '.btn', styles: 'button; .btn.primary is the main one' },
  { selector: '.field', styles: 'text box or picker' },
  { selector: '.segmented', styles: 'segmented control' },
  { selector: '.switch', styles: 'switch' },
  { selector: '.menu', styles: 'menu' },
  { selector: '.dialog', styles: 'dialog' },
  { selector: '.settings', styles: 'Settings' },
  { selector: '.palette', styles: 'command palette' },
] as const

export const THEME_GUIDE = [
  'Themes restyle Writan: its window, sidebars, menus and dialogs. They don’t change the documents themselves. In dark mode, Word, PowerPoint, Excel and PDF pages are dark: the `page` role sets their color in `variants.dark`, and the documents’ text and colors are worked out to read on it.',
  'A theme is the first choice for colors, a background picture and small CSS changes. It survives updates and needs no trust step. For anything else, like moving a sidebar or redrawing the tabs, change Writan’s frontend: read_app_frontend with guide: true.',
  '',
  'A theme has an `accent` (hex, for buttons, switches and focus rings) and two tones: `light` and `dark` (hex). Each appearance’s surfaces, borders and text are worked out from its tone, so text stays readable. Pick tones that carry the theme’s hue: Writan tints every surface with them. Give only one tone and the other is made from it.',
  '`variants.light` and `variants.dark` set single color roles for one appearance, over what the tones give. Prefer the tones; use roles to fix what they can’t. Values are hex, rgb() or hsl().',
  `Roles: ${ROLES.map((r) => `${r.key} (${r.hint.toLowerCase()})`).join('; ')}.`,
  '',
  'CSS: `css` is applied after the app’s own styles. Use `:root[data-theme="dark"]` or `:root[data-theme="light"]` for one appearance. Every color role is also a custom property (like --canvas, --panel, --fg) you can use.',
  'It can’t load files: no @import, no image-set(), and url() only with data: or #id. Rules that try are dropped.',
  'For a background image, copy a JPEG, PNG or WebP file of up to 16 MB to `<themesDir>/<themeId>.jpg` (or .png, .webp), beside the theme’s file. CSS shows it with `var(--theme-background-image)`, like `.home, .canvas { background: var(--theme-background-image) center / cover no-repeat; }`. Delete the file to remove it.',
  'The app’s own rules can be more specific. If a rule has no effect, add !important.',
  'Icons are `svg.lucide`.',
  '',
  'Selectors to rely on (other class names change between releases):',
  ...THEME_CSS_HOOKS.map((h) => `- ${h.selector}: ${h.styles}`),
  '',
  'Call view_app to see the result. Make small changes and look after each.',
  `To undo, set the theme "${DEFAULT_THEME_ID}", Writan’s own, or another built-in.`,
].join('\n')
