// Picking light, dark or the system's, and a theme: the same controls in Settings › Appearance and
// in the onboarding's look step. Styles are in settings.css.

import { Moon, Sun } from 'lucide-react'
import type { ReactNode } from 'react'
import type { Appearance, ThemeDef } from '../lib/themes'
import { orbBackground } from '../lib/themes'
import { useAppearance } from '../state/appearance'
import { useWorkspace } from '../state/workspace'
import { ChoiceTiles } from './ui'

/** System, Light or Dark. */
export function ModePicker() {
  const mode = useWorkspace((s) => s.themeMode)
  const setThemeMode = useWorkspace((s) => s.setThemeMode)
  return (
    <ChoiceTiles
      label="Light or dark"
      value={mode}
      onChange={setThemeMode}
      options={[
        { value: 'system', label: 'System', icon: <ModePicture half /> },
        { value: 'light', label: 'Light', icon: <ModePicture /> },
        { value: 'dark', label: 'Dark', icon: <ModePicture dark /> },
      ]}
    />
  )
}

/** Writan's window in a mode: a sidebar, a page and an inspector. `half` is light on one side and dark on the other. */
function ModePicture({ dark, half }: { dark?: boolean; half?: boolean }) {
  const window = (dark: boolean) => (
    <span className={`mode-window ${dark ? 'dark' : ''}`}>
      <i />
      <i />
      <i />
    </span>
  )
  return (
    <span className="mode-picture" aria-hidden>
      {window(!!dark)}
      {half && window(true)}
    </span>
  )
}

/** A card per theme: its light and dark orbs, and its name, which uses it for both. `extra` adds
 * controls after the name (Settings puts each theme's menu there). */
export function ThemeGrid({ themes, extra }: { themes: ThemeDef[]; extra?: (theme: ThemeDef) => ReactNode }) {
  const light = useAppearance((s) => s.light)
  const dark = useAppearance((s) => s.dark)
  const { use } = useAppearance.getState()
  return (
    <div className="theme-grid">
      {themes.map((t) => (
        <div key={t.id} className="theme-card">
          <div className="theme-orbs">
            <Orb theme={t} mode="light" selected={light === t.id} onSelect={() => use(t.id, 'light')} />
            <Orb theme={t} mode="dark" selected={dark === t.id} onSelect={() => use(t.id, 'dark')} />
          </div>
          <div className="theme-card-foot">
            <button type="button" className="theme-name" title="Use for light and dark" onClick={() => use(t.id)}>
              {t.name}
            </button>
            {extra?.(t)}
          </div>
        </div>
      ))}
    </div>
  )
}

/** One of a theme's two orbs: how it looks in light or in dark. Click one to use the theme for just that appearance. */
function Orb({ theme, mode, selected, onSelect }: { theme: ThemeDef; mode: Appearance; selected: boolean; onSelect: () => void }) {
  return (
    <button
      type="button"
      className={`theme-orb ${selected ? 'on' : ''}`}
      title={`Use for ${mode} mode only`}
      aria-label={`${theme.name}: use for ${mode} mode only`}
      aria-pressed={selected}
      onClick={onSelect}
    >
      <span className="theme-orb-ball" style={{ background: orbBackground(theme, mode) }} />
      {selected && <span className="theme-orb-badge">{mode === 'light' ? <Sun size={11} /> : <Moon size={11} />}</span>}
    </button>
  )
}
