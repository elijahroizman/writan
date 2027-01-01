// The part of the color themes the app needs to start: the built-in themes, the color roles, and
// the custom properties a theme sets. Reading theme files (VS Code's, T3 Code's and Writan's own)
// and the guide for agents are in lib/themes.ts, which loads only when there's a file to read or
// a theme to edit. See lib/themes.ts for what a theme is.

import { isDevCopy, systemLook } from './platform'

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
  /** Omarchy's theme in use (lib/omarchy.ts): it follows Omarchy and can't be edited or deleted. */
  omarchy?: boolean
  /** A published theme's background image: the file's extension and revision. */
  background?: { ext: string; revision: string }
}

export type Appearance = 'light' | 'dark'

/**
 * Writan's own: app.css's colors. Off a Mac its dark ones are the softer grays of Windows 11's and
 * GNOME's own apps, where a black frame looks out of place.
 */
const WRITAN: ThemeDef = {
  id: 'workspace',
  name: 'Writan',
  accent: '#4f8cff',
  light: '#e6e6e6',
  dark: '#1c1c1c',
  ...(systemLook ? { variants: { dark: { chrome: '#202020', panel: '#272727', raised: '#2f2f2f' } } } : {}),
}
/** Writan Dev's: Writan's own in burgundy, so the two are easy to tell apart. */
export const DEV_THEME: ThemeDef = { ...WRITAN, id: 'writan-dev', name: 'Writan Dev', accent: '#9e2a4b' }

/** A theme to copy or save. Writan's own leaves out the grays and the accent it takes from this computer's system. */
export function withoutSystemColors(theme: ThemeDef): ThemeDef {
  return theme.id === WRITAN.id || theme.id === DEV_THEME.id ? { ...theme, variants: undefined } : theme
}

/** The system's accent color, a shade for each appearance (src-tauri/src/accent.rs). Windows only. */
export type SystemAccent = Record<Appearance, string>

/** The built-in themes, with Writan's own in the system's accent color where it has one. */
export function builtInThemes(accent: SystemAccent | null): ThemeDef[] {
  if (!accent) return PRESET_THEMES
  return PRESET_THEMES.map((t) =>
    t.id === WRITAN.id ? { ...t, variants: { light: { ...t.variants?.light, accent: accent.light }, dark: { ...t.variants?.dark, accent: accent.dark } } } : t,
  )
}

export const DEFAULT_THEME_ID = isDevCopy ? DEV_THEME.id : WRITAN.id
/** The Omarchy theme's (lib/omarchy.ts). Not a published theme's id, so it can't clash with one. */
export const OMARCHY_THEME_ID = 'omarchy:live'

/**
 * Writan's own, then five of its own in one hue each: the surfaces carry a faint tint of it, layered
 * like Writan's neutrals, and the accent is the hue at full strength. `settle` works out every
 * color from the tones and the accent, for light and for dark. Well-known themes come in through
 * Add theme.
 */
export const PRESET_THEMES: ThemeDef[] = [
  ...(isDevCopy ? [DEV_THEME] : []),
  WRITAN,
  { id: 'clay', name: 'Clay', accent: '#d9572e', light: '#f0e1db', dark: '#281a15' },
  { id: 'saffron', name: 'Saffron', accent: '#b97a12', light: '#f0e9db', dark: '#282215' },
  { id: 'fern', name: 'Fern', accent: '#18935f', light: '#ddeee6', dark: '#16271f' },
  { id: 'tide', name: 'Tide', accent: '#1a8fc4', light: '#dbeaf0', dark: '#152328' },
  { id: 'lilac', name: 'Lilac', accent: '#8257e5', light: '#e3dbf0', dark: '#1c1528' },
]

/** Built-in themes Writan had before these; someone using one moves to Writan's own. */
export const RETIRED_THEME_IDS = ['iris', 'rose', 'grove', 'ocean', 'ember']

// ── Color roles: the app's CSS custom properties a theme can set

export interface RoleDef {
  key: string
  /** The custom property it sets. */
  css: string
  label: string
  group: 'Surfaces' | 'Text' | 'Lines' | 'Accent' | 'Status' | 'Documents'
  /** Where it shows, for the editor. */
  hint: string
  /** Used in this appearance only. */
  only?: Appearance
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
  { key: 'page', css: '--page', label: 'Dark page', group: 'Documents', hint: 'Word, PowerPoint, Excel and PDF pages in dark mode', only: 'dark' },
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

/** A tone for the other appearance, in the same hue, for a theme that gives only one. */
export function otherTone(tone: string, mode: Appearance): string {
  const [h, s] = toHsl(tone)
  return mode === 'dark' ? hsl(h, Math.min(0.75, s + 0.15), 0.88) : hsl(h, Math.min(0.5, s * 0.6), 0.13)
}

// ── Contrast
//
// Every theme goes through `settle` below, so a theme can't make text unreadable: imported VS Code
// themes, the user's own colors and the built-in tones all come out with the same guarantees.
// Ratios are WCAG 2's: text at least 4.5:1 on everything it sits on (7:1 for body text on the
// sidebars and blocks), quiet text 3:1, and the accent 3:1 against the surfaces it marks.

type Rgb = [number, number, number]

/** A color's channels (0 to 255) and alpha (0 to 1), or null for one that isn't hex, rgb() or hsl(). */
export function parseColor(value: string): [number, number, number, number] | null {
  const v = value.trim().toLowerCase()
  const hex = /^#([0-9a-f]{3,8})$/.exec(v)
  if (hex) {
    let h = hex[1]
    if (h.length === 3 || h.length === 4) h = [...h].map((c) => c + c).join('')
    if (h.length !== 6 && h.length !== 8) return null
    const n = (i: number) => parseInt(h.slice(i, i + 2), 16)
    return [n(0), n(2), n(4), h.length === 8 ? n(6) / 255 : 1]
  }
  const fn = /^(rgba?|hsla?)\(([^)]*)\)$/.exec(v)
  if (!fn) return null
  const parts = fn[2].split(/[\s,/]+/).filter(Boolean)
  if (parts.length < 3) return null
  const num = (p: string, whole: number) => (p.endsWith('%') ? (parseFloat(p) / 100) * whole : parseFloat(p))
  const alpha = parts[3] === undefined ? 1 : Math.min(1, Math.max(0, num(parts[3], 1)))
  const channels: number[] = fn[1].startsWith('rgb')
    ? [0, 1, 2].map((i) => num(parts[i], 255))
    : rgb(hsl(parseFloat(parts[0]), Math.min(1, num(parts[1], 100) / 100), Math.min(1, num(parts[2], 100) / 100)))
  if ([...channels, alpha].some((c) => !Number.isFinite(c))) return null
  return [...(channels.map((c) => Math.min(255, Math.max(0, c))) as Rgb), alpha]
}

/** `color` as it shows over `below`: a see-through color mixed with what's under it. */
function over(color: string, below: Rgb): Rgb {
  const c = parseColor(color)
  if (!c) return below
  return [0, 1, 2].map((i) => Math.round(c[i] * c[3] + below[i] * (1 - c[3]))) as Rgb
}

const hexOf = (c: Rgb) => `#${c.map((v) => Math.round(v).toString(16).padStart(2, '0')).join('')}`

/** WCAG relative luminance. */
export function luminance(c: Rgb) {
  const [r, g, b] = c.map((v) => {
    const s = v / 255
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

/** WCAG contrast ratio, from 1 to 21. */
export function contrast(a: Rgb, b: Rgb) {
  const x = luminance(a)
  const y = luminance(b)
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}

/**
 * The nearest shade of `color`, same hue and saturation, that passes `ok`: lighter when `up`,
 * darker otherwise. White or black when none does. `floor` stops a darkening at that lightness.
 */
function shift(exact: Rgb, ok: (c: Rgb) => boolean, up: boolean, floor = 0): Rgb {
  // Checked as it will be written, in whole channels.
  const color = rgb(hexOf(exact))
  if (ok(color)) return color
  const [h, s, l] = toHsl(hexOf(color))
  for (let step = 1; step <= 200; step++) {
    const next = up ? l + ((1 - l) * step) / 200 : l - ((l - floor) * step) / 200
    const c = rgb(hsl(h, s, next))
    if (ok(c)) return c
  }
  return rgb(hsl(h, s, up ? 1 : floor))
}

/** `share` of `hex` over white. */
const mix = (hex: string, share: number) => hexOf(rgb(hex).map((v) => v * share + 255 * (1 - share)) as Rgb)

/** A shade of `base` that stands `ratio` apart from it. */
const step = (base: Rgb, ratio: number, up: boolean, floor = 0) => shift(base, (c) => contrast(c, base) >= ratio, up, floor)

const minContrast = (c: Rgb, surfaces: Rgb[]) => Math.min(...surfaces.map((s) => contrast(c, s)))

/** What text needs on each surface: 7:1 for body text where documents and sidebars are, 4.5:1 elsewhere. */
export const CONTRAST = { fg: 7, fgOnControls: 4.5, fgMuted: 4.5, fgFaint: 3, accent: 3, onAccent: 4.5, scrollbar: 3 } as const

/** Aimed for over the rules, so see-through fills mixed by the browser can't round under them. */
const MARGIN = 0.04

/** Status colors app.css sets, which a theme's text checks start from. */
const STATUS = { danger: '#f2555a', success: '#3ecf8e', menuDanger: { dark: '#ff6b6f', light: '#c4282d' } } as const

/**
 * The Writan logo's four sheets, from the theme's accent (`--logo-left`, `-front`, `-back`,
 * `-right`). The ratios are the brand's own: its blue gives back the brand's colors.
 */
export function logoShades(accent: string) {
  const [h, s, l0] = toHsl(accent)
  const l = Math.min(0.72, Math.max(0.5, l0))
  return {
    left: hsl(h, s, l + (1 - l) * 0.27),
    front: hsl(h, s, l),
    back: hsl(h, s * 0.8, l * 0.878),
    right: hsl(h, s * 0.69, l * 0.788),
    // The accent tile's paler sheets.
    paleRight: mix(hsl(h, s, l), 0.25),
    paleFront: mix(hsl(h, s, l), 0.07),
    paleBack: mix(hsl(h, s, l), 0.35),
  }
}

// ── What a theme sets

/**
 * Every custom property a theme sets for one appearance. Starts from the colors the theme sets by
 * hand (`own`) and works out the rest from its tone; then moves what breaks the rules to the
 * nearest shade that doesn't, keeping its hue: text and the accent until they read, and surfaces
 * until they layer like the app's own (title bar darkest in dark, then sidebars, then blocks).
 */
function settle(theme: ThemeDef, mode: Appearance, own: RoleColors, accentColor: string): Record<string, string> {
  const dark = mode === 'dark'
  const [h, s] = toHsl(dark ? theme.dark : theme.light)
  // Strong enough that the hue reads on every surface, not just the orbs in Settings.
  // A gray tone stays gray.
  const tint = s < 0.02 ? 0 : dark ? Math.min(1, s * 1.15 + 0.08) * 0.5 : Math.min(1, s * 1.1 + 0.1) * 0.6
  const at = (l: number, sat = 1) => rgb(hsl(h, Math.min(1, tint * sat), l))
  const set = (role: Role) => (isColor(own[role]) ? (own[role] as string).trim() : undefined)
  const white: Rgb = [255, 255, 255]
  const black: Rgb = [0, 0, 0]
  const out: Record<string, string> = {}
  /** A color set by hand keeps its own spelling unless it had to move. */
  const put = (name: string, c: Rgb, given?: string) => (out[name] = given && hexOf(over(given, c)) === hexOf(c) && parseColor(given)?.[3] === 1 ? given : hexOf(c))

  // How light each kind of surface may be (as luminance), so that text can always read on all of
  // them at once. Dark panels stay above black so the title bar can sit under them, and light
  // ones below white so blocks can sit on them.
  const bounds = dark ? { panel: [0.0035, 0.045], page: [0, 0.06], control: [0, 0.1] } : { panel: [0.6, 0.93], page: [0.6, 1], control: [0.5, 1] }
  const within = (c: Rgb, [lo, hi]: number[]) => luminance(c) >= lo && luminance(c) <= hi
  const clamp = (c: Rgb, [lo, hi]: number[]) => (luminance(c) < lo ? shift(c, (x) => luminance(x) >= lo, true) : shift(c, (x) => luminance(x) <= hi, false))

  // Sidebars, documents and the active tab: one panel.
  const panelGiven = set('panel') ?? set('canvas')
  const panel = clamp(panelGiven ? over(panelGiven, dark ? black : white) : at(dark ? 0.085 : 0.965), bounds.panel)
  put('--panel', panel, panelGiven)
  // A canvas or active tab set apart from the panel stays apart; one the same as it follows it.
  for (const [role, name] of [['canvas', '--canvas'], ['tabActive', '--tab-active']] as const) {
    const given = set(role)
    if (given && given !== panelGiven) put(name, clamp(over(given, panel), bounds.page), given)
    else out[name] = out['--panel']
  }
  const canvas = over(out['--canvas'], panel)
  const tab = over(out['--tab-active'], panel)

  const chromeGiven = set('chrome')
  const chromeOwn = chromeGiven ? over(chromeGiven, black) : null
  // A tinted title bar keeps some of its hue (the floor) unless that leaves it too close to the panel.
  const tinted = step(panel, dark ? 1.2 : 1.1, false, dark ? 0.03 : 0)
  const chrome = chromeOwn && within(chromeOwn, bounds.control) && luminance(chromeOwn) < luminance(panel) && contrast(chromeOwn, panel) >= 1.06 ? chromeOwn : contrast(tinted, panel) >= 1.07 ? tinted : step(panel, 1.1, false)
  put('--chrome', chrome, chromeGiven)

  const block = step(panel, 1.07, true)
  put('--block', block)

  const raisedGiven = set('raised')
  const raisedOwn = raisedGiven ? over(raisedGiven, panel) : null
  const raised = raisedOwn && within(raisedOwn, bounds.control) && (dark ? luminance(raisedOwn) > luminance(panel) && contrast(raisedOwn, panel) >= 1.04 : luminance(raisedOwn) >= luminance(panel)) ? raisedOwn : dark ? step(panel, 1.12, true) : block
  put('--raised', raised, raisedGiven)

  const fieldGiven = set('field')
  const fieldOwn = fieldGiven ? over(fieldGiven, block) : null
  // A field stands off its block, but not so far that a row of them turns heavy.
  // Light fields are a grayer shade of the panel, under the block they sit on: a row of them in the
  // full tint is loud. (Darkening the near-white block itself would turn its trace of hue garish.)
  const under = (c: Rgb, ratio: number) => {
    const [ch, cs, cl] = toHsl(hexOf(c))
    return shift(rgb(hsl(ch, cs * 0.4, cl)), (x) => contrast(x, block) >= ratio, false)
  }
  const field = fieldOwn && within(fieldOwn, bounds.control) && contrast(fieldOwn, block) >= 1.05 && contrast(fieldOwn, block) <= 1.3 ? fieldOwn : dark ? step(block, 1.09, true) : under(panel, 1.09)
  put('--field', field, fieldGiven)
  const hoverGiven = set('fieldHover')
  const hoverOwn = hoverGiven ? over(hoverGiven, block) : null
  const fieldHover = hoverOwn && within(hoverOwn, bounds.control) && contrast(hoverOwn, field) >= 1.04 ? hoverOwn : step(field, 1.07, luminance(field) >= luminance(block))
  put('--field-hover', fieldHover, hoverGiven)

  // Lines and hover fills are see-through, so they suit any surface they cross.
  const veil = dark ? '255, 255, 255' : '0, 0, 0'
  out['--line'] = set('line') ?? `rgba(${veil}, ${dark ? 0.075 : 0.08})`
  out['--line-soft'] = set('lineSoft') ?? `rgba(${veil}, 0.05)`
  out['--hover'] = set('hover') ?? `rgba(${veil}, ${dark ? 0.05 : 0.04})`
  out['--press'] = set('press') ?? `rgba(${veil}, ${dark ? 0.08 : 0.065})`
  out['--selected'] = `rgba(${veil}, ${dark ? 0.08 : 0.065})`
  const selected = over(out['--selected'], block)

  // Text goes away from the panel: lighter on a dark one.
  const up = luminance(panel) < 0.18
  // Pages set by hand, kept light or dark enough for this appearance's text.
  const paper: Rgb[] = []
  for (const [role, name] of [['mdPaper', '--md-paper'], ['txtPaper', '--txt-paper']] as const) {
    const given = set(role)
    if (!given) continue
    const page = clamp(over(given, panel), bounds.page)
    put(name, page, given)
    paper.push(page)
  }

  // The accent marks things on the panel and on blocks, and its soft fill sits under text.
  const accentGiven = set('accent')
  const accent = shift(over(accentGiven ?? accentColor, panel), (c) => minContrast(c, [panel, block]) >= MARGIN + CONTRAST.accent, up)
  put('--accent', accent, accentGiven ?? accentColor)
  const fgStart = set('fg') ? over(set('fg') as string, panel) : at(up ? 0.93 : 0.11, up ? 0.4 : 0.5)
  const softGiven = set('accentSoft')
  const soft = softGiven && within(over(softGiven, panel), bounds.control) && within(over(softGiven, block), bounds.control) && contrast(over(softGiven, panel), fgStart) >= MARGIN + CONTRAST.fgOnControls && contrast(over(softGiven, panel), panel) >= 1.08 ? softGiven : `rgba(${accent.map(Math.round).join(', ')}, ${dark ? 0.16 : 0.12})`
  out['--accent-soft'] = soft
  const softs = [over(soft, panel), over(soft, block)]

  // White on the accent, as the app's blue has; dark text where white doesn't read.
  const accentFgGiven = set('accentFg')
  const onAccent = (c: Rgb) => contrast(c, accent)
  const ink = rgb(hsl(toHsl(hexOf(accent))[0], 0.45, 0.1))
  const accentFg = accentFgGiven && onAccent(over(accentFgGiven, accent)) >= MARGIN + CONTRAST.onAccent ? over(accentFgGiven, accent) : onAccent(white) >= 3 ? white : onAccent(ink) >= MARGIN + CONTRAST.onAccent ? ink : black
  put('--accent-fg', accentFg, accentFgGiven)

  const strong = [panel, block, canvas, tab, ...paper]
  const weak = [chrome, raised, field, fieldHover, selected, ...softs]
  const fg = shift(fgStart, (c) => minContrast(c, strong) >= MARGIN + CONTRAST.fg && minContrast(c, weak) >= MARGIN + CONTRAST.fgOnControls, up)
  put('--fg', fg, set('fg'))
  const muted = shift(set('fgMuted') ? over(set('fgMuted') as string, panel) : at(up ? 0.66 : 0.4, 0.35), (c) => minContrast(c, [...strong, ...weak]) >= MARGIN + CONTRAST.fgMuted, up)
  put('--fg-muted', muted, set('fgMuted'))
  const faint = shift(set('fgFaint') ? over(set('fgFaint') as string, panel) : at(up ? 0.53 : 0.55, 0.3), (c) => minContrast(c, [panel, block, canvas, field, raised]) >= MARGIN + CONTRAST.fgFaint, up)
  put('--fg-faint', faint, set('fgFaint'))
  // See-through, as the lines are, so it suits any surface. VS Code's themes set one too faint to
  // find without the gutter VS Code draws, so it gets more solid until it shows.
  const barGiven = set('scrollbar')
  const [r, g, b, a] = (barGiven && parseColor(barGiven)) || [...fg, 0.3]
  const barShows = (c: string) => [panel, block, canvas, raised].every((s) => contrast(over(c, s), s) >= MARGIN + CONTRAST.scrollbar)
  const bar = (alpha: number) => `rgba(${[r, g, b].map(Math.round).join(', ')}, ${alpha.toFixed(2)})`
  let solid = a
  while (solid < 1 && !barShows(bar(solid))) solid = Math.min(1, solid + 0.02)
  if (barGiven && barShows(barGiven)) out['--scrollbar'] = barGiven
  else out['--scrollbar'] = barShows(bar(solid)) ? bar(solid) : hexOf(shift([r, g, b], (c) => barShows(hexOf(c)), up))
  // The accent as text or an icon on its own soft fill, and on the panel.
  put('--accent-ink', shift(accent, (c) => minContrast(c, [...softs, panel, block]) >= MARGIN + CONTRAST.fgOnControls, up))

  const focus = set('focusStrong')
  if (focus) out['--focus-strong'] = focus

  // Status colors read as text on the panel, and in menus.
  const danger = shift(over(set('danger') ?? STATUS.danger, panel), (c) => minContrast(c, [panel, block]) >= MARGIN + CONTRAST.fgMuted, up)
  if (set('danger') || hexOf(danger) !== STATUS.danger) put('--danger', danger, set('danger'))
  const menuDanger = shift(over(set('menuDanger') ?? STATUS.menuDanger[mode], raised), (c) => contrast(c, raised) >= MARGIN + CONTRAST.fgMuted, up)
  if (set('menuDanger') || hexOf(menuDanger) !== STATUS.menuDanger[mode]) put('--menu-danger', menuDanger, set('menuDanger'))
  const success = shift(over(set('success') ?? STATUS.success, panel), (c) => minContrast(c, [panel, block]) >= MARGIN + CONTRAST.accent, up)
  if (set('success') || hexOf(success) !== STATUS.success) put('--success', success, set('success'))

  // Documents: Markdown follows the blocks unless it's set; plain text and code sit like a block.
  out['--txt-paper'] ??= out['--block']
  const codeGiven = set('mdCodeBg')
  const codeBg = codeGiven ? over(codeGiven, block) : dark ? step(block, 1.12, true) : under(panel, 1.06)
  put('--md-code-bg', codeBg, codeGiven)
  put('--md-code', shift(set('mdCode') ? over(set('mdCode') as string, codeBg) : fg, (c) => contrast(c, codeBg) >= MARGIN + CONTRAST.fgMuted, luminance(codeBg) < 0.18), set('mdCode'))

  // Word, PowerPoint, Excel and PDF pages in dark mode (engine/pageColors.ts): a shade over the
  // canvas, with the light text the documents' black turns into. Light mode shows real paper.
  if (dark) {
    const pageGiven = set('page')
    const page = clamp(pageGiven ? over(pageGiven, canvas) : step(canvas, 1.13, true), bounds.page)
    put('--page', page, pageGiven)
    put('--page-ink', shift(fg, (c) => contrast(c, page) >= MARGIN + CONTRAST.fg, true))
  }

  // Writan's own keeps the brand's blue, whatever accent the system gives it.
  const logo = logoShades(hexOf(accent))
  if (theme.id !== WRITAN.id && out['--accent'] !== WRITAN.accent) Object.assign(out, { '--logo-left': logo.left, '--logo-front': logo.front, '--logo-back': logo.back, '--logo-right': logo.right, '--logo-pale-right': logo.paleRight, '--logo-pale-front': logo.paleFront, '--logo-pale-back': logo.paleBack })
  return out
}

/** The custom properties a theme sets for one appearance, over app.css's defaults. */
export function themeVars(theme: ThemeDef, mode: Appearance): Record<string, string> {
  const own = theme.variants?.[mode] ?? {}
  const onlyAccent = Object.keys(own).every((role) => role === 'accent')
  // Writan's own keeps app.css's colors, which meet the same rules (tests/properties checks them).
  if (theme.id === WRITAN.id && onlyAccent && !own.accent) return {}
  const vars = settle(theme, mode, own, theme.accent)
  if (!onlyAccent || (theme.id !== DEV_THEME.id && theme.id !== WRITAN.id)) return vars
  // With an accent of their own, Writan's and Writan Dev's set only what it changes, and share the rest of app.css.
  const writan = settle(WRITAN, mode, {}, WRITAN.accent)
  return Object.fromEntries(Object.entries(vars).filter(([name, value]) => writan[name] !== value))
}

/** The theme's look in one appearance, for the orbs in Settings. */
export function orbBackground(theme: ThemeDef, mode: Appearance) {
  const own = theme.variants?.[mode] ?? {}
  const tone = (own.panel && toHex6(own.panel)) || (own.canvas && toHex6(own.canvas)) || (mode === 'dark' ? theme.dark : theme.light)
  const accent = (own.accent && toHex6(own.accent)) || theme.accent
  const [h, s, l] = toHsl(tone)
  const high = hsl(h, Math.min(1, s) * (mode === 'dark' ? 0.6 : 0.45), mode === 'dark' ? Math.min(0.34, l + 0.16) : 0.97)
  return `radial-gradient(circle at 30% 24%, ${high} 0%, ${tone} 52%, ${accent} 140%)`
}

// ── Published themes

export const THEME_CSS_MAX_LENGTH = 100_000
const THEME_ID = /^(?!(?:system|light|dark)$)[a-z0-9][a-z0-9-]{0,47}$/

/** Whether `id` can name a published theme: lowercase letters, digits and hyphens, not a built-in. */
export const isThemeId = (id: unknown): id is string => typeof id === 'string' && THEME_ID.test(id) && !PRESET_THEMES.some((t) => t.id === id)
