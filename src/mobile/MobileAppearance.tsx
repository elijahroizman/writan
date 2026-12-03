// Phone Settings › Appearance: light or dark, the theme, and Add a theme. A theme is one tap and
// used in both appearances; a different one for each is a row away, as iOS would put it.
import { Check, ChevronsUpDown, ClipboardPaste, FileUp, Minus, Palette, Plus, Search } from 'lucide-react'
import type { CSSProperties, ReactNode } from 'react'
import { useRef, useState } from 'react'
import { POPULAR, SORTS, useAddTheme, useThemeIcon } from '../components/AddTheme'
import { Spinner } from '../components/ui'
import type { OpenVsxSort, OpenVsxTheme } from '../lib/openVsx'
import { confirmDialog, openExternal } from '../lib/platform'
import type { Appearance, ThemeDef } from '../lib/themes'
import { flatSwatchColor, themeVars } from '../lib/themes'
import { allThemes, themeById, useAppearance } from '../state/appearance'
import { useWorkspace } from '../state/workspace'
import { ActionRow, CheckRow, Group, NavRow, SwitchRow, useNav } from './SettingsList'

/** The colors of Writan's own theme (app.css), which themeVars leaves to the stylesheet. */
const WRITAN: Record<Appearance, Record<string, string>> = {
  light: { '--canvas': '#e6e6e6', '--raised': '#ffffff', '--fg-muted': '#6b6b70', '--line': '#dadada', '--accent': '#4f8cff' },
  dark: { '--canvas': '#0f0f0f', '--raised': '#222222', '--fg-muted': '#a3a3a3', '--line': '#2a2a2a', '--accent': '#4f8cff' },
}

/** How the app looks in one appearance with a theme, for the pictures of light and dark. */
function lookStyle(theme: ThemeDef, mode: Appearance): CSSProperties {
  const v = { ...WRITAN[mode], ...themeVars(theme, mode) }
  return { '--look-canvas': v['--canvas'], '--look-raised': v['--raised'], '--look-muted': v['--fg-muted'], '--look-line': v['--line'], '--look-accent': v['--accent'] } as CSSProperties
}

const MODE_LABEL = { system: 'Automatic', light: 'Light', dark: 'Dark' } as const
export const modeLabel = (mode: keyof typeof MODE_LABEL) => MODE_LABEL[mode]

/** A theme in both appearances: its light look on the left, its dark on the right. */
function Swatch({ theme, mode }: { theme: ThemeDef; mode?: Appearance }) {
  return (
    <span className="ms-swatch" aria-hidden="true">
      {mode ? (
        <span style={{ background: flatSwatchColor(theme, mode) }} />
      ) : (
        <>
          <span style={{ background: flatSwatchColor(theme, 'light') }} />
          <span style={{ background: flatSwatchColor(theme, 'dark') }} />
        </>
      )}
    </span>
  )
}

export function AppearancePage({ editing, setEditing }: { editing: boolean; setEditing: (on: boolean) => void }) {
  const { push } = useNav()
  const mode = useWorkspace((s) => s.themeMode)
  const shown = useWorkspace((s) => s.theme)
  const setThemeMode = useWorkspace((s) => s.setThemeMode)
  const light = useAppearance((s) => s.light)
  const dark = useAppearance((s) => s.dark)
  const custom = useAppearance((s) => s.custom)
  const published = useAppearance((s) => s.published)
  const { use, remove } = useAppearance.getState()
  const themes = allThemes(custom, published)
  const lightTheme = themeById(light, custom, published)
  const darkTheme = themeById(dark, custom, published)
  const deletable = (t: ThemeDef) => !!t.custom && !t.published

  const removeTheme = async (t: ThemeDef) => {
    if (await confirmDialog('You can add it again from its file if you exported it.', { title: `Delete “${t.name}”?`, okLabel: 'Delete', danger: true })) {
      remove(t.id)
      if (!useAppearance.getState().custom.some(deletable)) setEditing(false)
    }
  }

  return (
    <>
      <Group label="Light or dark">
        <div className="ms-looks" role="radiogroup" aria-label="Appearance">
          {(['light', 'dark'] as const).map((m) => (
            <button key={m} type="button" role="radio" aria-checked={shown === m} className="ms-look" onClick={() => setThemeMode(m)}>
              <span className="ms-look-shot" style={lookStyle(m === 'light' ? lightTheme : darkTheme, m)}>
                <span className="ms-look-crumb" />
                <span className="ms-look-page">
                  <i />
                  <i />
                  <i />
                  <i />
                </span>
                <span className="ms-look-pill" />
              </span>
              <span className="ms-look-name">{MODE_LABEL[m]}</span>
              <span className="ms-radio">{shown === m && <Check size={14} strokeWidth={3.25} />}</span>
            </button>
          ))}
        </div>
        <SwitchRow label="Automatic" checked={mode === 'system'} onChange={(on) => setThemeMode(on ? 'system' : shown)} />
      </Group>
      <p className="ms-group-foot ms-foot-alone">Automatic follows your device’s light and dark setting.</p>

      {/* Which theme each mode uses, under the choice of mode it belongs to, upright and sideways. */}
      <Group footer="To use one theme in light mode and another in dark, choose each here.">
        <NavRow icon={<Swatch theme={lightTheme} mode="light" />} label="Light appearance" value={lightTheme.name} onClick={() => push('theme-light')} />
        <NavRow icon={<Swatch theme={darkTheme} mode="dark" />} label="Dark appearance" value={darkTheme.name} onClick={() => push('theme-dark')} />
      </Group>

      <Group header="Theme">
        {themes.map((t) => {
          const inLight = light === t.id
          const inDark = dark === t.id
          const canDelete = editing && deletable(t)
          return (
            <div key={t.id} className="ms-theme-row" data-editing={editing || undefined}>
              {editing && (
                <button type="button" className="ms-delete" aria-label={`Delete ${t.name}`} disabled={!canDelete} onClick={() => void removeTheme(t)}>
                  {canDelete && <Minus size={14} strokeWidth={3.5} />}
                </button>
              )}
              <CheckRow
                lead={<Swatch theme={t} />}
                label={t.name}
                sub={light !== dark && (inLight || inDark) ? (inLight ? 'In light mode' : 'In dark mode') : undefined}
                checked={inLight || inDark}
                disabled={editing}
                onClick={() => use(t.id)}
              />
            </div>
          )
        })}
        {!editing && <ActionRow icon={<Plus size={22} strokeWidth={2.25} className="ms-lead-icon" />} label="Add a theme" onClick={() => push('add-theme')} />}
      </Group>

    </>
  )
}

/** Whether Appearance has themes to delete, for its Edit button. */
export function useHasDeletableThemes() {
  return useAppearance((s) => s.custom.some((t) => t.custom && !t.published))
}

/** The theme for one appearance. */
export function ThemePickerPage({ mode }: { mode: Appearance }) {
  const chosen = useAppearance((s) => s[mode])
  const custom = useAppearance((s) => s.custom)
  const published = useAppearance((s) => s.published)
  const { use } = useAppearance.getState()
  return (
    <Group footer={mode === 'light' ? 'Writan uses this theme when it’s in light mode.' : 'Writan uses this theme when it’s in dark mode.'}>
      {allThemes(custom, published).map((t) => (
        <CheckRow key={t.id} lead={<Swatch theme={t} mode={mode} />} label={t.name} checked={chosen === t.id} onClick={() => use(t.id, mode)} />
      ))}
    </Group>
  )
}

const compact = new Intl.NumberFormat(undefined, { notation: 'compact', maximumFractionDigits: 1 })

/** Add a theme, as a page: search the community's themes, or add one from a file. */
export function AddThemePage() {
  const { query, setQuery, sort, setSort, results, searching, error, note, adding, added, install, fromText, fromFiles } = useAddTheme()
  const [paste, setPaste] = useState(false)
  const [json, setJson] = useState('')
  const file = useRef<HTMLInputElement>(null)
  const q = query.trim()
  const custom = useAppearance((s) => s.custom)
  const published = useAppearance((s) => s.published)
  const have = allThemes(custom, published).map((t) => t.name.toLowerCase())

  let found: ReactNode = null
  if (searching && !results)
    found = (
      <div className="ms-row ms-status">
        <Spinner size={16} /> Searching…
      </div>
    )
  else if (results && !results.length && !searching) found = <div className="ms-row ms-status">No free themes match “{q}”.</div>
  else if (results?.length)
    found = results.map((r) => <Result key={r.id} theme={r} state={added.has(r.id) ? 'added' : adding === r.id ? 'adding' : 'add'} disabled={adding !== null} onAdd={() => void install(r)} />)

  return (
    <>
      <div className="ms-search">
        <Search size={17} className="ms-search-icon" aria-hidden="true" />
        <input
          type="search"
          value={query}
          placeholder="Search themes"
          aria-label="Search themes"
          enterKeyHint="search"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          onChange={(e) => setQuery(e.currentTarget.value)}
          onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
        />
      </div>

      {error && (
        <p className="ms-group-foot ms-foot-alone ms-error" role="alert">
          {error}
        </p>
      )}

      {q ? (
        <Group
          label="Results"
          busy={searching}
          header={
            <span className="ms-head-row">
              Results
              <label className="ms-sort">
                {SORTS.find((s) => s.value === sort)?.label}
                <ChevronsUpDown size={14} aria-hidden="true" />
                <select value={sort} aria-label="Sort by" onChange={(e) => setSort(e.currentTarget.value as OpenVsxSort)}>
                  {SORTS.map((s) => (
                    <option key={s.value} value={s.value}>
                      {s.label}
                    </option>
                  ))}
                </select>
              </label>
            </span>
          }
          footer="Free themes shared by the community. They change Writan’s colors, not your documents."
        >
          {found ?? <div className="ms-row ms-status">Searching…</div>}
        </Group>
      ) : (
        <Group header="Popular" footer="Free themes shared by the community. They change Writan’s colors, not your documents.">
          {/* Each shows its versions to add, so it goes somewhere, with a chevron; one that's added says so. */}
          {POPULAR.map((p) => (
            <NavRow
              key={p}
              icon={<Search size={19} className="ms-lead-icon ms-lead-quiet" />}
              label={p}
              value={have.some((name) => name.includes(p.toLowerCase())) ? 'Added' : undefined}
              onClick={() => setQuery(p)}
            />
          ))}
        </Group>
      )}

      <Group header="From a file" footer={note ? <span role="status">{note}</span> : 'A theme file (.json) you exported from Writan, or a code editor’s color theme.'}>
        <ActionRow icon={<FileUp size={20} className="ms-lead-icon" />} label="Choose a theme file" onClick={() => file.current?.click()} />
        <ActionRow icon={<ClipboardPaste size={20} className="ms-lead-icon" />} label={paste ? 'Hide pasted theme' : 'Paste a theme'} onClick={() => setPaste(!paste)} />
        {paste && (
          <div className="ms-row ms-paste">
            <textarea
              spellCheck={false}
              autoCapitalize="off"
              autoCorrect="off"
              aria-label="Theme JSON"
              placeholder={'{\n  "name": "Dusk",\n  "accent": "#7aa2f7",\n  "light": "#dfe3f5",\n  "dark": "#1a1b26"\n}'}
              value={json}
              onChange={(e) => setJson(e.currentTarget.value)}
            />
            <button type="button" className="ms-get" disabled={!json.trim()} onClick={() => fromText([{ name: 'Pasted theme', text: json }]) && setJson('')}>
              Add
            </button>
          </div>
        )}
      </Group>
      <input
        ref={file}
        type="file"
        accept=".json,.jsonc,application/json"
        multiple
        hidden
        onChange={(e) => {
          const files = [...(e.currentTarget.files ?? [])]
          e.currentTarget.value = ''
          void fromFiles(files)
        }}
      />
    </>
  )
}

function Result({ theme, state, disabled, onAdd }: { theme: OpenVsxTheme; state: 'add' | 'adding' | 'added'; disabled: boolean; onAdd: () => void }) {
  const icon = useThemeIcon(theme)
  return (
    <div className="ms-row ms-result" data-icon="">
      <span className="ms-result-icon">{icon ? <img src={icon} alt="" draggable={false} /> : <Palette size={22} />}</span>
      <span className="ms-row-text">
        <span className="ms-row-label">{theme.name}</span>
        <span className="ms-row-sub">
          {theme.publisher} · {compact.format(theme.downloads)} downloads
        </span>
        {theme.description && <span className="ms-result-desc">{theme.description}</span>}
        {theme.sourceUrl && (
          <button type="button" className="ms-inline-link" onClick={() => void openExternal(theme.sourceUrl!)}>
            {theme.license} · Source
          </button>
        )}
      </span>
      <button type="button" className="ms-get" data-state={state} disabled={state !== 'add' || disabled} aria-label={state === 'added' ? `${theme.name} added` : `Add ${theme.name}`} onClick={onAdd}>
        {state === 'adding' ? <Spinner size={14} /> : state === 'added' ? 'Added' : 'Add'}
      </button>
    </div>
  )
}
