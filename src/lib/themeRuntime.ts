// The part of the color themes the app needs to start: the built-in themes, the color roles, and
// the custom properties a theme sets. Reading theme files (VS Code's, T3 Code's and Writan's own)
// and the guide for agents are in lib/themes.ts, which loads only when there's a file to read or
// a theme to edit. See lib/themes.ts for what a theme is.

export interface ThemeDef {
  id: string
  name: string
  /** #rrggbb. Buttons, selections and focus rings. */
  accent: string
  /** #rrggbb. Tints the light appearance's surfaces. */
  light: string
  /** #rrggbb. Tints the dark appearance's surfaces. */
  dark: string
  /** Colors set by hand, over the ones worked out from the tones, for each appearance. */
  variants?: Partial<Record<Appearance, RoleColors>>
  /** Styles applied after the app's own. */
  css?: string
  /** Saved in this browser: it can be edited and deleted. */
  custom?: boolean
  /** From the themes folder. */
  published?: boolean
  /** A published theme's background image: the file's extension and revision. */
  background?: { ext: string; revision: string }
}

export type Appearance = 'light' | 'dark'

export const DEFAULT_THEME_ID = 'workspace'

export const PRESET_THEMES: ThemeDef[] = [
  { id: DEFAULT_THEME_ID, name: 'Writan', accent: '#4f8cff', light: '#e6e6e6', dark: '#1c1c1c' },
  { id: 'iris', name: 'Iris', accent: '#6d5ce8', light: '#cfc8f7', dark: '#221d3d' },
  { id: 'rose', name: 'Rose', accent: '#d6477f', light: '#f5cddd', dark: '#36182a' },
  { id: 'grove', name: 'Grove', accent: '#2f9a64', light: '#c9e5cf', dark: '#16301f' },
  { id: 'ocean', name: 'Ocean', accent: '#2f7fc8', light: '#c5dfee', dark: '#112d40' },
  { id: 'ember', name: 'Ember', accent: '#d9692a', light: '#f3d2bd', dark: '#35200f' },
]

// ── Color roles: the app's CSS custom properties a theme can set

export interface RoleDef {
  key: string
  /** The custom property it sets. */
  css: string
  label: string
  group: 'Surfaces' | 'Text' | 'Lines' | 'Accent' | 'Status' | 'Documents'
  /** Where it shows, for the editor. */
  hint: string
}

export const ROLES = [
  { key: 'canvas', css: '--canvas', label: 'Background', group: 'Surfaces', hint: 'Behind documents and Home' },
  { key: 'chrome', css: '--chrome', label: 'Title bar', group: 'Surfaces', hint: 'The tab bar and the window around everything' },
  { key: 'panel', css: '--panel', label: 'Sidebars', group: 'Surfaces', hint: 'Sidebars, the inspector and Settings' },
  { key: 'raised', css: '--raised', label: 'Raised', group: 'Surfaces', hint: 'Menus, cards, dialogs and popovers' },
  { key: 'tabActive', css: '--tab-active', label: 'Active tab', group: 'Surfaces', hint: 'The tab you’re on' },
  { key: 'field', css: '--field', label: 'Fields', group: 'Surfaces', hint: 'Text boxes, buttons and pickers' },
  { key: 'fieldHover', css: '--field-hover', label: 'Fields on hover', group: 'Surfaces', hint: 'A field or button under the pointer' },
  { key: 'hover', css: '--hover', label: 'Hover', group: 'Surfaces', hint: 'A row or icon under the pointer' },
  { key: 'press', css: '--press', label: 'Pressed', group: 'Surfaces', hint: 'A row or icon being clicked' },
  { key: 'fg', css: '--fg', label: 'Text', group: 'Text', hint: 'Most text and icons' },
  { key: 'fgMuted', css: '--fg-muted', label: 'Secondary text', group: 'Text', hint: 'Hints, labels and quieter icons' },
  { key: 'fgFaint', css: '--fg-faint', label: 'Faint text', group: 'Text', hint: 'Placeholders and the quietest details' },
  { key: 'line', css: '--line', label: 'Borders', group: 'Lines', hint: 'Dividers and outlines' },
  { key: 'lineSoft', css: '--line-soft', label: 'Soft borders', group: 'Lines', hint: 'Lighter dividers inside panels' },
  { key: 'scrollbar', css: '--scrollbar', label: 'Scrollbars', group: 'Lines', hint: 'Scrollbar thumbs' },
  { key: 'accent', css: '--accent', label: 'Accent', group: 'Accent', hint: 'Primary buttons, switches and focus rings' },
  { key: 'accentFg', css: '--accent-fg', label: 'Text on accent', group: 'Accent', hint: 'Text on primary buttons' },
  { key: 'accentSoft', css: '--accent-soft', label: 'Selection', group: 'Accent', hint: 'Selected rows and selected text' },
  { key: 'focusStrong', css: '--focus-strong', label: 'Strong focus', group: 'Accent', hint: 'Focus rings in menus and on light fills' },
  { key: 'danger', css: '--danger', label: 'Danger', group: 'Status', hint: 'Errors and destructive buttons' },
  { key: 'menuDanger', css: '--menu-danger', label: 'Danger in menus', group: 'Status', hint: 'Delete and similar menu items' },
  { key: 'success', css: '--success', label: 'Success', group: 'Status', hint: 'Done and connected' },
  { key: 'mdPaper', css: '--md-paper', label: 'Markdown page', group: 'Documents', hint: 'The page behind Markdown text' },
  { key: 'mdCodeBg', css: '--md-code-bg', label: 'Markdown code', group: 'Documents', hint: 'Code blocks in Markdown' },
  { key: 'mdCode', css: '--md-code', label: 'Markdown code text', group: 'Documents', hint: 'Text in Markdown code blocks' },
  { key: 'txtPaper', css: '--txt-paper', label: 'Text page', group: 'Documents', hint: 'The page behind plain text files' },
] as const satisfies readonly RoleDef[]

export type Role = (typeof ROLES)[number]['key']
export type RoleColors = Partial<Record<Role, string>>

export const ROLE_KEYS: readonly Role[] = ROLES.map((r) => r.key)

// ── Colors

const HEX = /^#[0-9a-f]{6}$/i
export const isHex = (value: unknown): value is string => typeof value === 'string' && HEX.test(value)

const NUMBERS = String.raw`[\d.\s,%/+-]*`
/** A color a role may hold: hex, or rgb() and hsl() with plain numbers. Nothing that can load a file. */
const COLOR = new RegExp(String.raw`^(#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})|(?:rgba?|hsla?)\(${NUMBERS}\))$`, 'i')
export const isColor = (value: unknown): value is string => typeof value === 'string' && value.length <= 64 && COLOR.test(value.trim())

/** `#rrggbb` from `#rgb`, or null for anything else. */
export function toHex6(value: string): string | null {
  const v = value.trim().toLowerCase()
  if (/^#[0-9a-f]{6}$/.test(v)) return v
  if (/^#[0-9a-f]{3}$/.test(v)) return `#${[...v.slice(1)].map((c) => c + c).join('')}`
  return null
}

export function rgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16)
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255]
}

export function toHsl(hex: string): [number, number, number] {
  const [r, g, b] = rgb(hex).map((v) => v / 255)
  const max = Math.max(r, g, b)
  const min = Math.min(r, g, b)
  const l = (max + min) / 2
  if (max === min) return [0, 0, l]
  const d = max - min
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
  const h = max === r ? (g - b) / d + (g < b ? 6 : 0) : max === g ? (b - r) / d + 2 : (r - g) / d + 4
  return [h * 60, s, l]
}

/** h in degrees, s and l from 0 to 1. */
export function hsl(h: number, s: number, l: number) {
  const k = (n: number) => (n + h / 30) % 12
  const a = s * Math.min(l, 1 - l)
  const f = (n: number) => l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1))
  return `#${[f(0), f(8), f(4)].map((v) => Math.round(v * 255).toString(16).padStart(2, '0')).join('')}`
}

/** Black or white, whichever reads on `hex`. */
function textOn(hex: string) {
  const [r, g, b] = rgb(hex).map((v) => {
    const c = v / 255
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.45 ? '#111111' : '#ffffff'
}

// ── What a theme sets

/** The custom properties worked out from a theme's tones, for one appearance. */
function derivedVars(theme: ThemeDef, mode: Appearance, accentColor: string): Record<string, string> {
  const [accentR, accentG, accentB] = rgb(accentColor)
  const accent = {
    '--accent': accentColor,
    '--accent-fg': textOn(accentColor),
    '--accent-soft': `rgba(${accentR}, ${accentG}, ${accentB}, ${mode === 'dark' ? 0.22 : 0.16})`,
  }
  // Writan's own keeps app.css's colors, and its accent unless a variant changes it.
  if (theme.id === DEFAULT_THEME_ID) return accentColor === theme.accent ? {} : accent
  const [h, s] = toHsl(mode === 'dark' ? theme.dark : theme.light)
  if (mode === 'dark') {
    // Strong enough that the hue reads on every surface, not just the orbs in Settings.
    const tint = Math.min(1, s * 1.15 + 0.08) * 0.62
    const at = (l: number, extra = 0) => hsl(h, Math.min(1, tint * (1 + extra)), l / 100)
    return {
      ...accent,
      '--chrome': at(9.5),
      '--panel': at(12),
      '--canvas': at(7),
      '--raised': at(15.5),
      '--line': at(21, -0.1),
      '--line-soft': at(16, -0.1),
      '--field': at(17),
      '--field-hover': at(21),
      '--tab-active': at(16.5),
      '--fg': at(94, -0.55),
      '--fg-muted': at(70, -0.3),
      '--fg-faint': at(53, -0.2),
      '--md-paper': at(9.5),
      '--md-code-bg': at(14),
      '--txt-paper': at(9.5),
    }
  }
  const tint = Math.min(1, s * 1.1 + 0.1) * 0.78
  const at = (l: number, extra = 0) => hsl(h, Math.min(1, tint * (1 + extra)), l / 100)
  return {
    ...accent,
    '--chrome': at(89.5),
    '--panel': at(95),
    '--canvas': at(86.5),
    '--raised': at(99),
    '--line': at(81, -0.15),
    '--line-soft': at(87, -0.15),
    '--field': at(90.5),
    '--field-hover': at(86.5),
    '--tab-active': at(98.5),
    '--fg': at(13, -0.45),
    '--fg-muted': at(40, -0.35),
    '--fg-faint': at(55, -0.3),
    '--md-paper': at(99.5),
    '--md-code-bg': at(93),
    '--txt-paper': at(99.5),
  }
}

/** The custom properties a theme sets for one appearance, over app.css's defaults. */
export function themeVars(theme: ThemeDef, mode: Appearance): Record<string, string> {
  const own = theme.variants?.[mode] ?? {}
  const accent = own.accent && toHex6(own.accent) ? (toHex6(own.accent) as string) : theme.accent
  const vars = derivedVars(theme, mode, accent)
  for (const role of ROLES) {
    const value = own[role.key]
    if (isColor(value)) vars[role.css] = value.trim()
  }
  return vars
}

/** The theme's look in one appearance, for the orbs in Settings. */
export function orbBackground(theme: ThemeDef, mode: Appearance) {
  const own = theme.variants?.[mode] ?? {}
  const tone = (own.canvas && toHex6(own.canvas)) || (mode === 'dark' ? theme.dark : theme.light)
  const accent = (own.accent && toHex6(own.accent)) || theme.accent
  const [h, s, l] = toHsl(tone)
  const high = hsl(h, Math.min(1, s) * (mode === 'dark' ? 0.6 : 0.45), mode === 'dark' ? Math.min(0.34, l + 0.16) : 0.97)
  return `radial-gradient(circle at 30% 24%, ${high} 0%, ${tone} 52%, ${accent} 175%)`
}

// ── Published themes

export const THEME_CSS_MAX_LENGTH = 100_000
const THEME_ID = /^(?!(?:system|light|dark)$)[a-z0-9][a-z0-9-]{0,47}$/

/** Whether `id` can name a published theme: lowercase letters, digits and hyphens, not a built-in. */
export const isThemeId = (id: unknown): id is string => typeof id === 'string' && THEME_ID.test(id) && !PRESET_THEMES.some((t) => t.id === id)
