import { useRef, useState } from 'react'
import { Download, FileUp, Link, Trash2 } from 'lucide-react'
import { ThemeGrid } from '../components/ThemePicker'
import { useAppearance } from '../state/appearance'
import { useWorkspace } from '../state/workspace'
import { PRESET_THEMES, parseThemeFile } from '../lib/themes'
import { confirmDialog } from '../lib/platform'
import { Heading, Row, Segments, Toggle } from './Controls'

const maxBytes = 1024 * 1024
const newId = () => 'custom-' + crypto.randomUUID()

// Resolve only public GitHub files, never send a token or load remote stylesheets.
export async function fromGitHub(link: string) {
  const url = new URL(link)
  if (url.protocol !== 'https:' || url.username || url.password || url.port) throw Error('Use an HTTPS link to a public theme on GitHub.')
  if (url.hostname === 'github.com' && /^\/[^/]+\/[^/]+\/blob\//.test(url.pathname)) {
    url.hostname = 'raw.githubusercontent.com'
    url.pathname = url.pathname.replace('/blob/', '/')
  }
  if (url.hostname !== 'raw.githubusercontent.com' || !/^\/[^/]+\/[^/]+\/.+\/.+\.jsonc?$/i.test(url.pathname))
    throw Error('Open the theme’s JSON file on GitHub and copy its link.')
  const res = await fetch(url.origin + url.pathname, { credentials: 'omit', redirect: 'error', signal: AbortSignal.timeout(15000) })
  if (!res.ok || !res.body) throw Error('Couldn’t read this theme. Check that the file is public.')
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let text = '',
    size = 0
  for (;;) {
    const { value, done } = await reader.read()
    if (done) return text + decoder.decode()
    size += value.length
    if (size > maxBytes) {
      await reader.cancel()
      throw Error('Choose a theme under 1 MB.')
    }
    text += decoder.decode(value, { stream: true })
  }
}

export default function Appearance({ back }: { back: () => void }) {
  const mode = useWorkspace((s) => s.themeMode)
  const custom = useAppearance((s) => s.custom)
  const real = useAppearance((s) => s.realPages)
  const pdfReal = useAppearance((s) => s.pdfRealPages)
  const [adding, add] = useState(false)
  const [link, setLink] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const picker = useRef<HTMLInputElement>(null)
  const { save, use: select, remove, setRealPages, setPdfRealPages } = useAppearance.getState()
  const close = () => {
    add(false)
    setError('')
    setLink('')
  }
  async function load(file?: File) {
    setError('')
    setBusy(true)
    try {
      if (file && file.size > maxBytes) throw Error('Choose a theme under 1 MB.')
      const theme = parseThemeFile(
        file ? await file.text() : await fromGitHub(link.trim()),
        (file?.name ?? link.split('/').pop() ?? 'Theme').replace(/\.jsonc?$/i, ''),
      )
      const id = newId()
      save({ ...theme, css: undefined, id, custom: true })
      select(id)
      close()
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <>
      <Heading title={adding ? 'Add theme' : 'Appearance'} back close={adding ? close : back} />
      <div className="m-scroll" key={adding ? 'add' : 'themes'}>
        {adding ? (
          <form
            onSubmit={(e) => {
              e.preventDefault()
              void load()
            }}
          >
            <div className="m-group">
              <Row icon={<FileUp />} onClick={() => picker.current?.click()}>
                Choose a theme file
              </Row>
            </div>
            <input
              ref={picker}
              hidden
              type="file"
              accept=".json,.jsonc,application/json"
              onChange={(e) => {
                const file = e.target.files?.[0]
                if (file) void load(file)
                e.target.value = ''
              }}
            />
            <h3>From GitHub</h3>
            <div className="m-group">
              <label className="m-row">
                <Link />
                <input
                  aria-label="GitHub theme URL"
                  type="url"
                  placeholder="https://github.com/…"
                  value={link}
                  onChange={(e) => setLink(e.target.value)}
                />
              </label>
            </div>
            <button className="m-primary" disabled={busy || !link.trim()}>
              {busy ? 'Reading…' : 'Import from GitHub'}
            </button>
            <p>Choose a Writan, T3 Code or VS Code colour theme. Only colours are imported.</p>
            {error && <p role="alert">{error}</p>}
          </form>
        ) : (
          <>
            <Segments options={['system', 'light', 'dark']} value={mode} change={useWorkspace.getState().setThemeMode} />
            <div className="m-group">
              <Toggle checked={!real} change={(v) => setRealPages(!v)}>
                Dark pages in dark mode
              </Toggle>
              {!real && (
                <Toggle checked={!pdfReal} change={(v) => setPdfRealPages(!v)}>
                  Dark PDF pages
                </Toggle>
              )}
            </div>
            <h3>Themes</h3>
            <div className="m-theme-actions">
              <button onClick={() => add(true)}>
                <Download size={18} />
                Add theme
              </button>
            </div>
            <ThemeGrid
              themes={[...custom, ...PRESET_THEMES]}
              extra={(t) =>
                t.custom ? (
                  <button
                    aria-label={'Remove ' + t.name}
                    onClick={async () => {
                      if (await confirmDialog('Remove this imported theme?', { title: t.name, danger: true, okLabel: 'Remove' })) remove(t.id)
                    }}
                  >
                    <Trash2 size={18} />
                  </button>
                ) : null
              }
            />
            <p>Tap a circle to set light or dark mode separately. Tap the name to use both.</p>
          </>
        )}
      </div>
    </>
  )
}
