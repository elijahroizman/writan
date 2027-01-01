// Which color theme is used in light and in dark, the user's own themes, and the ones published
// in the themes folder (src-tauri/src/themes.rs) by people and their agents. See lib/themes.ts.
// The appearance itself (light, dark, or the system's) is `theme` in the workspace store.
//
// Under every theme is the system's look (styles/system.css), which nobody picks.
//
// Only lib/themeRuntime.ts loads at startup. The theme file reader (lib/themes.ts) loads when the
// themes folder has a file in it, and the CSS checker (lib/themeCss.ts) when a theme has CSS.

import { create } from 'zustand'
import { isTauri, isWindows, joinPath, listen, systemLook, systemScrollbars } from '../lib/platform'
import type { Appearance, RoleColors, SystemAccent, ThemeDef } from '../lib/themeRuntime'
import { builtInThemes, DEFAULT_THEME_ID, isColor, isHex, isThemeId, OMARCHY_THEME_ID, PRESET_THEMES, RETIRED_THEME_IDS, ROLE_KEYS, THEME_CSS_MAX_LENGTH, themeVars } from '../lib/themeRuntime'
import type { OmarchyPalette } from '../lib/omarchy'
import { setPageColors, setPdfRealPages } from '../engine/pageColors'
import { useWorkspace } from './workspace'

const KEY = 'workspace.appearance'
/** Whether documents show their real, white pages in dark mode. */
const REAL_PAGES_KEY = 'workspace.realPages'
/** Whether PDFs show their real, white pages in dark mode while other documents turn dark. */
const PDF_REAL_PAGES_KEY = 'workspace.pdfRealPages'
/** Windows' accent color as last read, so the window opens in it. */
const ACCENT_KEY = 'workspace.systemAccent'
/** 2: the built-in themes became well-known ones (RETIRED_THEME_IDS went). */
const VERSION = 2

interface AppearanceState {
  /** Theme ids for each appearance. */
  light: string
  dark: string
  custom: ThemeDef[]
  /** The themes folder's, newest read. */
  published: ThemeDef[]
  /** Where the themes folder is, once known. */
  themesDir: string | null
  /** Omarchy's theme in use, on Omarchy only (lib/omarchy.ts). */
  omarchy: ThemeDef | null
  /** Hyprland's corners, as CSS that goes under every theme's own. On Omarchy only. */
  corners: string | null
  /** Windows' accent color, which Writan's own theme takes. */
  accent: SystemAccent | null
  /** The theme editor's draft, shown in place of the theme in use while it's open. */
  preview: { theme: ThemeDef; mode: Appearance } | null
  /** One appearance, or both when `mode` is omitted. */
  use(id: string, mode?: Appearance): void
  /** Adds a theme, or replaces the custom theme with the same id. */
  save(theme: ThemeDef): void
  remove(id: string): void
  setPreview(preview: AppearanceState['preview']): void
  /** In dark mode, documents show their real white pages instead of dark ones (engine/pageColors.ts). */
  realPages: boolean
  setRealPages(real: boolean): void
  /** PDFs keep their real pages in dark mode while other documents turn dark. */
  pdfRealPages: boolean
  setPdfRealPages(real: boolean): void
}

/** A stored theme's colors and css, keeping only what's valid. */
function cleanVariants(value: unknown): ThemeDef['variants'] {
  if (!value || typeof value !== 'object') return undefined
  const out: NonNullable<ThemeDef['variants']> = {}
  for (const mode of ['light', 'dark'] as const) {
    const colors = (value as Record<string, unknown>)[mode]
    if (!colors || typeof colors !== 'object') continue
    const kept: RoleColors = {}
    for (const key of ROLE_KEYS) {
      const c = (colors as Record<string, unknown>)[key]
      if (isColor(c)) kept[key] = c
    }
    if (Object.keys(kept).length) out[mode] = kept
  }
  return Object.keys(out).length ? out : undefined
}

/** Whether a theme was ever picked here. Until one is, Writan on Omarchy uses Omarchy's. */
function picked() {
  try {
    return localStorage.getItem(KEY) !== null
  } catch {
    return true
  }
}

function load(): Pick<AppearanceState, 'light' | 'dark' | 'custom'> {
  const none = { light: DEFAULT_THEME_ID, dark: DEFAULT_THEME_ID, custom: [] }
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(KEY) || 'null')
    if (typeof parsed !== 'object' || parsed === null) return none
    const p = parsed as Record<string, unknown>
    const custom = (Array.isArray(p.custom) ? p.custom : [])
      .filter((t): t is ThemeDef => !!t && typeof t.id === 'string' && typeof t.name === 'string' && isHex(t.accent) && isHex(t.light) && isHex(t.dark))
      .map((t) => {
        const theme: ThemeDef = { id: t.id, name: t.name.slice(0, 48), accent: t.accent, light: t.light, dark: t.dark, custom: true }
        const variants = cleanVariants(t.variants)
        if (variants) theme.variants = variants
        if (typeof t.css === 'string' && t.css.trim()) theme.css = t.css.slice(0, THEME_CSS_MAX_LENGTH)
        return theme
      })
    // A published theme isn't read yet, so its id is kept; an unknown one shows the default. Saved
    // before version 2, a retired built-in's id moves to Writan's own (after that, it can name a
    // theme in the themes folder).
    const retired = (id: unknown) => p.v !== VERSION && RETIRED_THEME_IDS.includes(id as string)
    const known = (id: unknown) => typeof id === 'string' && !retired(id) && (id === OMARCHY_THEME_ID || PRESET_THEMES.some((t) => t.id === id) || custom.some((t) => t.id === id) || isThemeId(id))
    return { light: known(p.light) ? (p.light as string) : DEFAULT_THEME_ID, dark: known(p.dark) ? (p.dark as string) : DEFAULT_THEME_ID, custom }
  } catch {
    return none
  }
}

function loadFlag(key: string) {
  try {
    return JSON.parse(localStorage.getItem(key) || 'false') === true
  } catch {
    return false
  }
}

function loadAccent(): SystemAccent | null {
  if (!isTauri || !isWindows) return null
  try {
    return readAccent(JSON.parse(localStorage.getItem(ACCENT_KEY) || 'null'))
  } catch {
    return null
  }
}

function readAccent(value: unknown): SystemAccent | null {
  const { light, dark } = (value ?? {}) as Record<string, unknown>
  return isHex(light) && isHex(dark) ? { light, dark } : null
}

function saveFlag(key: string, on: boolean) {
  try {
    localStorage.setItem(key, JSON.stringify(on))
  } catch (err) {
    console.warn('Page colors weren’t saved', err)
  }
}

export const useAppearance = create<AppearanceState>((set, get) => {
  const persist = () => {
    const { light, dark, custom } = get()
    try {
      localStorage.setItem(KEY, JSON.stringify({ v: VERSION, light, dark, custom }))
    } catch (err) {
      console.warn('Themes weren’t saved', err)
    }
  }
  return {
    ...load(),
    published: [],
    themesDir: null,
    omarchy: null,
    corners: null,
    accent: loadAccent(),
    preview: null,
    realPages: loadFlag(REAL_PAGES_KEY),
    setRealPages: (realPages) => {
      set({ realPages })
      saveFlag(REAL_PAGES_KEY, realPages)
    },
    pdfRealPages: loadFlag(PDF_REAL_PAGES_KEY),
    setPdfRealPages: (pdfRealPages) => {
      set({ pdfRealPages })
      saveFlag(PDF_REAL_PAGES_KEY, pdfRealPages)
    },
    use: (id, mode) => {
      set(mode === 'light' ? { light: id } : mode === 'dark' ? { dark: id } : { light: id, dark: id })
      persist()
    },
    save: (theme) => {
      const next: ThemeDef = { ...theme, custom: true, published: undefined, background: undefined }
      const custom = get().custom.some((t) => t.id === theme.id) ? get().custom.map((t) => (t.id === theme.id ? next : t)) : [...get().custom, next]
      set({ custom })
      persist()
    },
    remove: (id) => {
      const { light, dark } = get()
      set({ custom: get().custom.filter((t) => t.id !== id), light: light === id ? DEFAULT_THEME_ID : light, dark: dark === id ? DEFAULT_THEME_ID : dark })
      persist()
    },
    setPreview: (preview) => set({ preview }),
  }
})

/** Built-in, then Omarchy's on Omarchy, then published, then the user's own. A custom theme with a published one's id wins. */
export function allThemes(custom = useAppearance.getState().custom, published = useAppearance.getState().published, omarchy = useAppearance.getState().omarchy, accent = useAppearance.getState().accent): ThemeDef[] {
  const mine = new Set(custom.map((t) => t.id))
  return [...builtInThemes(accent), ...(omarchy ? [omarchy] : []), ...published.filter((t) => !mine.has(t.id)), ...custom]
}
export const themeById = (id: string, custom = useAppearance.getState().custom, published = useAppearance.getState().published, omarchy = useAppearance.getState().omarchy) =>
  allThemes(custom, published, omarchy).find((t) => t.id === id) ?? PRESET_THEMES[0]

// ── The themes folder

let reading: Promise<void> | null = null
let again: Promise<void> | null = null

/**
 * Reads the themes folder again. Files that aren't valid themes are left out. Asked while a read
 * is under way, it resolves after a fresh one, so a file just written is in it.
 */
export function refreshPublished(): Promise<void> {
  if (!isTauri) return Promise.resolve()
  if (reading) {
    again ??= reading.then(() => {
      again = null
      return refreshPublished()
    })
    return again
  }
  reading = readFolder().finally(() => {
    reading = null
  })
  return reading
}

async function readFolder() {
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const read = await invoke<{ dir: string; themes: { id: string; text: string; background: ThemeDef['background'] | null }[]; omarchy?: OmarchyPalette | null; accent?: unknown } | null>('themes_read')
    // Nothing to read (a test build's stand-in for the app answers nothing).
    if (!read || !Array.isArray(read.themes)) return
    const { dir, themes } = read
    // Omarchy's reader loads only on Omarchy. Mid-switch its palette can be missing for a moment;
    // the last one stays until the new one is read.
    const reader = read.omarchy ? await import('../lib/omarchy') : null
    const omarchy = reader && read.omarchy ? reader.omarchyTheme(read.omarchy) : null
    const corners = reader && read.omarchy ? reader.omarchyCorners(read.omarchy) : null
    const accent = readAccent(read.accent)
    const shown = useAppearance.getState().accent
    if (accent && (accent.light !== shown?.light || accent.dark !== shown.dark)) {
      useAppearance.setState({ accent })
      try {
        localStorage.setItem(ACCENT_KEY, JSON.stringify(accent))
      } catch (err) {
        console.warn('The accent color wasn’t saved', err)
      }
    }
    const published: ThemeDef[] = []
    // The reader for theme files loads only when there's a file to read.
    if (themes.length) {
      const { parseThemeFile } = await import('../lib/themes')
      for (const entry of themes) {
        if (!isThemeId(entry.id)) continue
        try {
          published.push({ ...parseThemeFile(entry.text, entry.id), id: entry.id, published: true, ...(entry.background ? { background: entry.background } : {}) })
        } catch (err) {
          console.warn(`Theme ${entry.id}.json left out: ${(err as Error).message}`)
        }
      }
    }
    useAppearance.setState(omarchy ? { themesDir: dir, published, omarchy, corners } : { themesDir: dir, published })
    if (omarchy && !picked()) useAppearance.getState().use(omarchy.id)
  } catch (err) {
    console.warn('Themes folder', err)
  }
}

/** Writes a theme into the themes folder as `<id>.json`, and reads the folder again. */
export async function publishTheme(id: string, file: object): Promise<string> {
  const { invoke } = await import('@tauri-apps/api/core')
  const path = await invoke<string>('theme_publish', { id, text: `${JSON.stringify(file, null, 2)}\n` })
  await refreshPublished()
  return path
}

/** Deletes a published theme's file and background from the themes folder, and reads the folder again. */
export async function unpublishTheme(id: string): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('theme_delete', { id })
  const { light, dark, use } = useAppearance.getState()
  if (light === id) use(DEFAULT_THEME_ID, 'light')
  if (dark === id) use(DEFAULT_THEME_ID, 'dark')
  await refreshPublished()
}

/** Where a published theme's file is. */
export const publishedThemePath = (dir: string, id: string) => joinPath(dir, `${id}.json`)

// ── Putting it on the page

let applied: string[] = []
let themeCss: Promise<typeof import('../lib/themeCss')> | null = null
/** The last CSS asked for was a theme's own, so a theme without CSS has to take it off. */
let cssShown = false
/** Goes up each time CSS is asked for, so CSS that loads after the theme changed again is dropped. */
let cssGeneration = 0

/** A theme's own CSS. Its checker (lib/themeCss.ts) loads the first time a theme has CSS. */
function applyCss(css: string | undefined) {
  if (!css && !cssShown) return
  cssShown = !!css
  const generation = ++cssGeneration
  themeCss ??= import('../lib/themeCss')
  void themeCss.then(
    ({ applyThemeCss }) => {
      if (generation === cssGeneration) applyThemeCss(css)
    },
    (err) => {
      themeCss = null
      console.warn('Theme CSS', err)
    },
  )
}

/** The background image's blob URL, by theme and revision. */
let backdrop: { key: string; url: string } | null = null
let backdropWanted = ''

/** A published theme's background image, as `--theme-background-image`. */
async function applyBackground(theme: ThemeDef) {
  const root = document.documentElement
  const bg = theme.published && theme.background
  const key = bg ? `${theme.id}:${bg.revision}` : ''
  backdropWanted = key
  if (!bg) {
    root.style.removeProperty('--theme-background-image')
    return
  }
  if (backdrop?.key !== key) {
    try {
      const { invoke } = await import('@tauri-apps/api/core')
      const data = await invoke<ArrayBuffer | number[]>('theme_background', { id: theme.id, ext: bg.ext })
      // Tauri's fallback transport sends bytes as a list of numbers.
      const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : new Uint8Array(data)
      const type = bg.ext === 'jpg' || bg.ext === 'jpeg' ? 'image/jpeg' : `image/${bg.ext}`
      const url = URL.createObjectURL(new Blob([bytes as BlobPart], { type }))
      if (backdropWanted !== key) return URL.revokeObjectURL(url)
      if (backdrop) URL.revokeObjectURL(backdrop.url)
      backdrop = { key, url }
    } catch (err) {
      console.warn('Theme background', err)
      return
    }
  }
  if (backdropWanted === key && backdrop) root.style.setProperty('--theme-background-image', `url("${backdrop.url}")`)
}

/** The theme showing now, and in which appearance. */
export function shownTheme(): { theme: ThemeDef; mode: Appearance } {
  const { light, dark, preview } = useAppearance.getState()
  if (preview) return preview
  const mode = useWorkspace.getState().theme
  return { theme: themeById(mode === 'dark' ? dark : light), mode }
}

/** Puts the appearance and its theme's colors on <html>. */
function apply() {
  const root = document.documentElement
  const { theme, mode } = shownTheme()
  root.dataset.theme = mode
  for (const name of applied) root.style.removeProperty(name)
  const vars = themeVars(theme, mode)
  for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value)
  applied = Object.keys(vars)
  // The theme's own comes last, so it can still change the corners.
  applyCss([useAppearance.getState().corners, theme.css].filter(Boolean).join('\n'))
  void applyBackground(theme)
  applyPageColors()
  if (isTauri && isWindows) void syncWindowTheme()
  syncOmarchyIcon()
}

/** What Writan last told the app about its icon on Omarchy, and whether a look is due. */
let omarchyIcon: boolean | null = null
let omarchyIconDue = false
/**
 * On Omarchy, Writan's icon in Omarchy's launcher and dock follows the theme: drawn like Omarchy's
 * own apps while Writan uses the Omarchy theme, Writan's own icon with any other theme
 * (src-tauri/src/omarchy_icons.rs). The theme editor's preview doesn't change it. Off Omarchy, or
 * before Omarchy's palette is read, there's nothing to say.
 */
function syncOmarchyIcon() {
  // Once the changes made together have landed: on a first run, Omarchy's palette arrives a step
  // before the Omarchy theme is put in use, and the icon shouldn't go out and back in between.
  if (omarchyIconDue) return
  omarchyIconDue = true
  queueMicrotask(() => {
    omarchyIconDue = false
    const { light, dark, omarchy } = useAppearance.getState()
    if (!isTauri || !omarchy) return
    const on = (useWorkspace.getState().theme === 'dark' ? dark : light) === OMARCHY_THEME_ID
    if (on === omarchyIcon) return
    omarchyIcon = on
    void import('@tauri-apps/api/core').then(({ invoke }) => invoke('omarchy_icon', { on })).catch((err) => console.warn('Omarchy icon', err))
  })
}

/** Dark pages in dark mode, in the theme's colors, unless the real pages are asked for. */
function applyPageColors() {
  setPdfRealPages(useAppearance.getState().pdfRealPages)
  const { mode } = shownTheme()
  if (mode !== 'dark' || useAppearance.getState().realPages) return setPageColors(null)
  const style = getComputedStyle(document.documentElement)
  setPageColors({ page: style.getPropertyValue('--page').trim(), ink: style.getPropertyValue('--page-ink').trim() })
}

/** Popup menus, dialogs and WebView2's own controls on Windows follow the app's light or dark. */
async function syncWindowTheme() {
  const { themeMode } = useWorkspace.getState()
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_window_theme', { theme: themeMode === 'system' ? null : themeMode }).catch((err) => console.warn('Window theme', err))
}

/** Applies now, and again whenever the appearance or the theme changes. */
export function startAppearance() {
  if (systemLook) document.documentElement.dataset.system = systemLook
  if (systemScrollbars) document.documentElement.dataset.scrollbars = 'system'
  apply()
  useWorkspace.subscribe((s, prev) => (s.theme !== prev.theme || s.themeMode !== prev.themeMode) && apply())
  useAppearance.subscribe((s, prev) => {
    if (s.realPages !== prev.realPages || s.pdfRealPages !== prev.pdfRealPages) applyPageColors()
    if (s.light === prev.light && s.dark === prev.dark && s.custom === prev.custom && s.preview === prev.preview && s.published === prev.published && s.omarchy === prev.omarchy && s.corners === prev.corners && s.accent === prev.accent) return
    apply()
  })
  void refreshPublished()
  void listen('themes-changed', () => void refreshPublished())
}
