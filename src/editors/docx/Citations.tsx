// The dialog for a citation, and for the sources citations are made from.

import { type ReactNode, useState } from 'react'
import { Button, Checkbox, SelectField, TextField } from '../../components/ui'
import { personNamed } from '../../engine/word/names'
import type { Cited, Source, WordEngine } from '../../engine/word/engine'
import { showError } from '../../lib/platform'
import { Dialog } from './Dialog'
import { type DialogProps, StyleField } from './References'

/** The everyday kinds of source, with what to ask about each, by Word's names. */
const KINDS: Record<string, { label: string; fields: string[] }> = {
  Book: { label: 'Book', fields: ['Title', 'Year', 'City', 'Publisher', 'Edition'] },
  BookSection: { label: 'Book section', fields: ['Title', 'BookTitle', 'Year', 'Pages', 'City', 'Publisher'] },
  JournalArticle: { label: 'Journal article', fields: ['Title', 'JournalName', 'Year', 'Volume', 'Issue', 'Pages'] },
  ArticleInAPeriodical: { label: 'Article in a periodical', fields: ['Title', 'PeriodicalTitle', 'Year', 'Month', 'Day', 'Pages'] },
  ConferenceProceedings: { label: 'Conference paper', fields: ['Title', 'ConferenceName', 'Year', 'Pages', 'City', 'Publisher'] },
  Report: { label: 'Report', fields: ['Title', 'Year', 'Institution', 'City', 'Publisher'] },
  InternetSite: { label: 'Website', fields: ['Title', 'InternetSiteTitle', 'URL', 'Year', 'Month', 'Day', 'YearAccessed', 'MonthAccessed', 'DayAccessed'] },
  DocumentFromInternetSite: { label: 'Document from a website', fields: ['Title', 'InternetSiteTitle', 'URL', 'Year', 'Month', 'Day', 'YearAccessed', 'MonthAccessed', 'DayAccessed'] },
  Misc: { label: 'Other', fields: ['Title', 'PublicationTitle', 'Year', 'City', 'Publisher'] },
}
const LABELS: Record<string, string> = {
  BookTitle: 'Book',
  JournalName: 'Journal',
  PeriodicalTitle: 'Periodical',
  ConferenceName: 'Conference',
  InternetSiteTitle: 'Website',
  PublicationTitle: 'Published in',
  YearAccessed: 'Year read',
  MonthAccessed: 'Month read',
  DayAccessed: 'Day read',
}
/** Word's own name for a field, as words: "StateProvince" is "State province". */
const labelOf = (name: string) => LABELS[name] ?? name.replace(/(?<=[a-z])[A-Z]/g, (c) => ` ${c.toLowerCase()}`)

type Names = Source['names'][string]

/** People as Word has them typed: "Baker, Anna Lee; Jones, Mary". */
const written = (names: Names | undefined) => (typeof names === 'string' ? names : (names ?? []).map(([last, first, middle]) => [last, [first, middle].filter(Boolean).join(' ')].filter(Boolean).join(', ')).join('; '))

const people = (text: string) =>
  text
    .split(';')
    .filter((name) => name.trim())
    .map((name) => personNamed(name.trim()))

const cite = (tag: string): Cited => ({ tag, pages: '', volume: '', prefix: '', suffix: '', noAuthor: false, noYear: false, noTitle: false })

export function CitationDialog({ there, run, onClose, editor }: DialogProps & { editor: WordEngine }) {
  const now = there.cites.citation
  const [cites, setCites] = useState(there.cites)
  const { sources } = cites
  const [cited, setCited] = useState<Cited[]>(now ?? [])
  const [style, setStyle] = useState(cites.style ?? '')
  /** The source that's being made or changed. */
  const [source, setSource] = useState<Source | null>(sources.length ? null : { tag: '', kind: 'Book', fields: {}, names: {} })
  const save = (cited: Cited[], source: Source | null) => run({ do: 'cite', cited, source, style, change: !!now }, 'Writan couldn’t add the citation')
  /** Changes the sources, and stays open. */
  const change = (draft: { do: string; [key: string]: unknown }, failed: string) => {
    if (!editor.runAndReveal<boolean>({ cmd: 'references', draft })) return void showError('Nothing was changed.', failed)
    setCites(editor.references()!.cites)
    setSource(null)
  }

  if (source)
    return (
      <SourceDialog
        source={source}
        save={source.tag ? 'Save' : 'Cite'}
        // One in a style Writan doesn't have is only cited in another.
        style={!source.tag && !cites.style && <StyleField there={there} value={style} onChange={setStyle} />}
        ready={!!source.tag || !!style}
        onClose={() => (sources.length ? setSource(null) : onClose())}
        onSave={(source) => (source.tag ? change({ do: 'source', source, change: source.tag }, 'Writan couldn’t change the source') : save([...cited, cite('')], source))}
      />
    )
  const only = cited.length === 1 ? cited[0] : null
  const known = only && sources.find((s) => s.tag === only.tag)
  const set = (by: Partial<Cited>) => only && setCited([{ ...only, ...by }])
  const toggle = (tag: string) => setCited(cited.some((c) => c.tag === tag) ? cited.filter((c) => c.tag !== tag) : [...cited, cite(tag)])
  return (
    <Dialog title={now ? 'Edit citation' : 'Citation'} size="wide" onClose={onClose} save={now ? 'Save' : 'Cite'} ready={cited.length > 0 && !!style} onRemove={now ? () => run({ do: 'removeCitation' }, 'Writan couldn’t remove the citation') : undefined} onSave={() => save(cited, null)}>
      <StyleField there={there} value={style} onChange={setStyle} />
      <div className="list ed-list reference-items" role="group" aria-label="Sources">
        {sources.map((s) => {
          const on = cited.some((c) => c.tag === s.tag)
          return (
            <button key={s.tag} type="button" className={`list-item ${on ? 'active' : ''}`} aria-pressed={on} onClick={() => toggle(s.tag)}>
              <span className="label">{s.text}</span>
            </button>
          )
        })}
      </div>
      <div className="source-actions">
        <Button onClick={() => setSource({ tag: '', kind: 'Book', fields: {}, names: {} })}>New source</Button>
        <Button disabled={!known} onClick={() => known && setSource(known)}>
          Edit source
        </Button>
        <Button disabled={!known || known.cited} title={known?.cited ? 'It’s cited in the document' : undefined} onClick={() => known && (setCited([]), change({ do: 'removeSource', tag: known.tag }, 'Writan couldn’t delete the source'))}>
          Delete source
        </Button>
      </div>
      {only && (
        <>
          <TextField label="Pages" maxLength={40} value={only.pages} onChange={(e) => set({ pages: e.currentTarget.value })} />
          <Checkbox label="Leave out the author" checked={only.noAuthor} onChange={(noAuthor) => set({ noAuthor })} />
          <Checkbox label="Leave out the year" checked={only.noYear} onChange={(noYear) => set({ noYear })} />
        </>
      )}
    </Dialog>
  )
}

function SourceDialog({ source, save, style, ready, onClose, onSave }: { source: Source; save: string; style: ReactNode; ready: boolean; onClose: () => void; onSave: (source: Source) => void }) {
  const [kind, setKind] = useState(source.kind)
  const [fields, setFields] = useState(source.fields)
  const [typed, setTyped] = useState<Record<string, string>>(() => Object.fromEntries(Object.entries(source.names).map(([role, names]) => [role, written(names)])))
  const [group, setGroup] = useState(typeof source.names.Author === 'string')
  // Then what else is known of it, for one from Word.
  const shown = [...new Set([...(KINDS[kind]?.fields ?? ['Title', 'Year']), ...Object.keys(source.fields).filter((f) => !['Guid', 'RefOrder', 'LCID'].includes(f))])]
  const roles = [...new Set(['Author', ...(kind === 'BookSection' ? ['Editor'] : []), ...Object.keys(source.names)])]
  const names = () => {
    const out: Source['names'] = {}
    for (const role of roles) {
      const text = (typed[role] ?? '').trim()
      // What wasn't touched stays as it was.
      if (role in source.names && text === written(source.names[role]) && (role !== 'Author' || group === (typeof source.names.Author === 'string'))) out[role] = source.names[role]
      else if (text) out[role] = role === 'Author' && group ? text : people(text)
    }
    return out
  }
  const kinds = Object.entries(KINDS).map(([value, { label }]) => ({ value, label }))
  return (
    <Dialog title={source.tag ? 'Edit source' : 'New source'} size="wide" onClose={onClose} save={save} ready={ready && (Object.values(fields).some((v) => v.trim()) || Object.values(typed).some((v) => v.trim()))} onSave={() => onSave({ tag: source.tag, kind, fields, names: names() })}>
      {style}
      <SelectField label="Kind" value={kind} options={KINDS[kind] ? kinds : [...kinds, { value: kind, label: labelOf(kind) }]} onChange={setKind} />
      {roles.map((role) => (
        <TextField key={role} label={role === 'ProducerName' ? 'Producer' : labelOf(role)} autoFocus={role === 'Author'} placeholder={role === 'Author' && group ? undefined : 'Last, First; Last, First'} maxLength={2000} value={typed[role] ?? ''} onChange={(e) => setTyped({ ...typed, [role]: e.currentTarget.value })} />
      ))}
      <Checkbox label="The author is an organization" checked={group} onChange={setGroup} />
      {shown.map((name) => (
        <TextField key={name} label={labelOf(name)} maxLength={2000} value={fields[name] ?? ''} onChange={(e) => setFields({ ...fields, [name]: e.currentTarget.value })} />
      ))}
    </Dialog>
  )
}
