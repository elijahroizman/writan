// The dialogs for captions, cross-references, bookmarks, tables of figures, indexes and bibliographies.

import '../../components/share.css'
import { useState } from 'react'
import { Button, Checkbox, EmptyState, Modal, Segmented, SelectField, TextField } from '../../components/ui'
import type { CaptionNumbers, IndexEntry, IndexLook, RefItem, RefPart, RefShow, RefTarget, References, WordEngine } from '../../engine/word/engine'
import { CitationDialog } from './Citations'
import { showError } from '../../lib/platform'

export type ReferenceDialog = 'caption' | 'reference' | 'bookmark' | 'figures' | 'entry' | 'index' | 'citation' | 'bibliography'

const FORMATS = [
  { value: 'decimal', label: '1, 2, 3' },
  { value: 'lowerLetter', label: 'a, b, c' },
  { value: 'upperLetter', label: 'A, B, C' },
  { value: 'lowerRoman', label: 'i, ii, iii' },
  { value: 'upperRoman', label: 'I, II, III' },
]
/** What Word offers between a chapter's number and the caption's. */
const BETWEEN = [
  { value: '-', label: 'Hyphen (1-1)' },
  { value: '.', label: 'Period (1.1)' },
  { value: ':', label: 'Colon (1:1)' },
  { value: '—', label: 'Em dash (1—1)' },
  { value: '–', label: 'En dash (1–1)' },
]
const NEW = '\n'

export function ReferenceDialogs({ kind, editor, onClose }: { kind: ReferenceDialog; editor: WordEngine; onClose: () => void }) {
  const [there] = useState(() => editor.references())
  if (!there) return null
  const run = (draft: { do: string; [key: string]: unknown }, failed: string) => {
    if (editor.runAndReveal<boolean>({ cmd: 'references', draft })) onClose()
    else void showError('Nothing was changed.', failed)
  }
  const props = { there, run, onClose }
  if (kind === 'caption') return <CaptionDialog {...props} />
  if (kind === 'figures') return <FiguresDialog {...props} />
  if (kind === 'entry') return <EntryDialog {...props} />
  if (kind === 'index') return <IndexDialog {...props} />
  if (kind === 'citation') return <CitationDialog {...props} editor={editor} />
  if (kind === 'bibliography') return <BibliographyDialog {...props} />
  if (kind === 'bookmark') return <BookmarkDialog {...props} editor={editor} />
  return <CrossReferenceDialog {...props} />
}

export interface DialogProps {
  there: References
  run: (draft: { do: string; [key: string]: unknown }, failed: string) => void
  onClose: () => void
}

/** The frame they share: a title, the fields, and what to do with them. */
export function Dialog({ title, children, onClose, onSave, onRemove, save, ready = true, wide }: { title: string; children: React.ReactNode; onClose: () => void; onSave: () => void; onRemove?: () => void; save: string; ready?: boolean; wide?: boolean }) {
  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className={`dialog style-dialog ${wide ? 'reference-dialog' : ''}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby="reference-title"
        onSubmit={(e) => {
          e.preventDefault()
          if (ready) onSave()
        }}
      >
        <div className="dialog-text">
          <h2 id="reference-title">{title}</h2>
        </div>
        <div className="style-fields">{children}</div>
        <div className="dialog-actions">
          {onRemove && (
            <Button variant="danger" onClick={onRemove}>
              Remove
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={!ready}>
            {save}
          </Button>
        </div>
      </form>
    </Modal>
  )
}

function CaptionDialog({ there, run, onClose }: DialogProps) {
  const now = there.caption
  const [picked, setPicked] = useState(now?.label ?? (there.item === 'table' ? 'Table' : there.item === 'equation' ? 'Equation' : 'Figure'))
  const [own, setOwn] = useState('')
  const label = picked === NEW ? own.trim() : picked
  const known = there.labels.find((l) => l.label === picked)
  const [text, setText] = useState(now?.text ?? '')
  const [above, setAbove] = useState(there.item === 'table')
  const [bare, setBare] = useState(now?.bare ?? false)
  // Every caption with a label is numbered alike, so these start as the label's are.
  const [changed, setChanged] = useState<Partial<CaptionNumbers>>({})
  const numbers: CaptionNumbers = { format: 'decimal', chapter: null, between: '-', ...known?.numbers, ...changed }
  const pick = (value: string) => (setPicked(value), setChanged({}))

  return (
    <Dialog
      title={now ? 'Edit caption' : 'Caption'}
      onClose={onClose}
      save={now ? 'Save' : 'Add'}
      ready={/^\p{L}/u.test(label)}
      onRemove={now ? () => run({ do: 'removeCaption' }, 'Writan couldn’t remove the caption') : undefined}
      onSave={() => run({ do: 'caption', label, text, above, bare, numbers, change: !!now }, 'Writan couldn’t add the caption')}
    >
      <SelectField label="Label" value={picked} options={[...there.labels.map((l) => ({ value: l.label, label: l.label })), { value: NEW, label: 'New label…' }]} onChange={pick} />
      {picked === NEW && <TextField aria-label="New label" placeholder="Label" autoFocus maxLength={40} value={own} onChange={(e) => setOwn(e.currentTarget.value)} />}
      <TextField label="Text" autoFocus maxLength={1000} value={text} onChange={(e) => setText(e.currentTarget.value)} />
      {!now && (
        <Segmented
          value={above ? 'above' : 'below'}
          onChange={(v) => setAbove(v === 'above')}
          options={[
            { value: 'above', label: 'Above' },
            { value: 'below', label: 'Below' },
          ]}
        />
      )}
      <Checkbox label="Leave out the label" checked={bare} onChange={setBare} />
      <SelectField label="Numbers" value={numbers.format} options={FORMATS} onChange={(format) => setChanged({ ...changed, format })} />
      <SelectField
        label="Chapter number"
        value={String(numbers.chapter ?? '')}
        options={[{ value: '', label: 'None' }, ...Array.from({ length: 9 }, (_, i) => ({ value: String(i + 1), label: `From Heading ${i + 1}` }))]}
        onChange={(v) => setChanged({ ...changed, chapter: v ? Number(v) : null })}
      />
      {numbers.chapter && (
        <SelectField
          label="Between them"
          value={numbers.between}
          options={BETWEEN.some((b) => b.value === numbers.between) ? BETWEEN : [...BETWEEN, { value: numbers.between, label: numbers.between || 'Nothing' }]}
          onChange={(between) => setChanged({ ...changed, between })}
        />
      )}
    </Dialog>
  )
}

/** What a cross-reference can show of each kind of thing, with the part of a caption it's to. */
const SHOWS: Record<string, { value: string; label: string; show: RefShow; part?: RefPart }[]> = {
  numbers: [
    { value: 'relativeNumber', label: 'Number', show: 'relativeNumber' },
    { value: 'number', label: 'Number, last level only', show: 'number' },
    { value: 'fullNumber', label: 'Number, all levels', show: 'fullNumber' },
  ],
  text: [{ value: 'text', label: 'Text', show: 'text' }],
  caption: [
    { value: 'whole', label: 'Whole caption', show: 'text' },
    { value: 'label', label: 'Label and number', show: 'text', part: 'label' },
    { value: 'words', label: 'Text only', show: 'text', part: 'text' },
  ],
  note: [
    { value: 'note', label: 'Number', show: 'note' },
    { value: 'raisedNote', label: 'Number, raised', show: 'raisedNote' },
  ],
  place: [
    { value: 'page', label: 'Page number', show: 'page' },
    { value: 'place', label: 'Above or below', show: 'place' },
  ],
}

function CrossReferenceDialog({ there, run, onClose }: DialogProps) {
  const now = there.reference
  const same = (a: RefTarget | null, b: RefTarget | null) => JSON.stringify(a) === JSON.stringify(b)
  const kinds: { value: string; label: string; items: RefItem[]; shows: (typeof SHOWS)[string] }[] = [
    { value: 'heading', label: 'Heading', items: there.headings, shows: [...SHOWS.text, ...SHOWS.numbers, ...SHOWS.place] },
    { value: 'numbered', label: 'Numbered item', items: there.numbered, shows: [...SHOWS.numbers, ...SHOWS.text, ...SHOWS.place] },
    { value: 'bookmark', label: 'Bookmark', items: there.bookmarks, shows: [...SHOWS.text, ...SHOWS.numbers, ...SHOWS.place] },
    { value: 'footnote', label: 'Footnote', items: there.footnotes, shows: [...SHOWS.note, ...SHOWS.place] },
    { value: 'endnote', label: 'Endnote', items: there.endnotes, shows: [...SHOWS.note, ...SHOWS.place] },
    ...there.labels.map((l) => ({ value: `caption ${l.label}`, label: l.label, items: l.captions, shows: [...SHOWS.caption, ...SHOWS.place] })),
  ]
  const kindsHere = kinds.filter((k) => k.items.length)
  const [kindId, setKind] = useState(() => (kindsHere.find((k) => k.items.some((i) => same(i.to, now?.to ?? null))) ?? kindsHere[0])?.value ?? 'heading')
  const kind = kinds.find((k) => k.value === kindId)!
  const [to, setTo] = useState<RefTarget | null>(now?.to ?? null)
  const item = kind.items.find((i) => same(i.to, to))
  // Only what has a number can show it. (A bookmark can be on anything.)
  const shows = kind.shows.filter((s) => !SHOWS.numbers.includes(s) || kind.value === 'bookmark' || !item || !!item.number)
  const [showId, setShow] = useState(() => kind.shows.find((s) => s.show === now?.show && (s.part ?? 'whole') === now.part)?.value ?? kind.shows[0].value)
  const show = shows.find((s) => s.value === showId) ?? shows[0]
  const [link, setLink] = useState(now?.link ?? true)
  const [place, setPlace] = useState(now?.place ?? false)
  const [between, setBetween] = useState(now?.between ?? '')
  const places = SHOWS.numbers.includes(show) || show.show === 'page'
  const save = (to: RefTarget) =>
    run(
      { do: 'reference', to, part: show.part ?? 'whole', show: show.show, place: places && place, link, between: show.show === 'fullNumber' && between ? between : null, change: !!now },
      'Writan couldn’t add the cross-reference',
    )

  return (
    <Dialog
      title={now ? 'Edit cross-reference' : 'Cross-reference'}
      wide
      onClose={onClose}
      save={now ? 'Save' : 'Insert'}
      ready={!!item}
      onRemove={now ? () => run({ do: 'removeReference' }, 'Writan couldn’t remove the cross-reference') : undefined}
      onSave={() => item && save(item.to)}
    >
      {kindsHere.length ? (
        <>
          <SelectField
            label="Refer to"
            value={kindId}
            options={kindsHere.map(({ value, label }) => ({ value, label }))}
            onChange={(v) => {
              setKind(v)
              setTo(null)
              const next = kinds.find((k) => k.value === v)!.shows
              if (!next.some((s) => s.value === showId)) setShow(next[0].value)
            }}
          />
          <div className="list ed-list reference-items" role="group" aria-label={kind.label}>
            {kind.items.map((i, k) => (
              <button key={k} type="button" className={`list-item ${i === item ? 'active' : ''}`} aria-pressed={i === item} onClick={() => setTo(i.to)} onDoubleClick={() => save(i.to)}>
                <span className="label">{'mark' in i.to ? i.to.mark : [i.number, i.text].filter(Boolean).join(' ') || 'No text'}</span>
              </button>
            ))}
          </div>
          <SelectField label="Show" value={show.value} options={shows.map(({ value, label }) => ({ value, label }))} onChange={setShow} />
          {show.show === 'fullNumber' && <TextField label="Between levels" maxLength={10} value={between} onChange={(e) => setBetween(e.currentTarget.value)} />}
          {places && <Checkbox label="Say above or below" checked={place} onChange={setPlace} />}
          <Checkbox label="Link to it" checked={link} onChange={setLink} />
        </>
      ) : (
        <EmptyState>Nothing to refer to yet. Add a heading, numbered item, caption, note or bookmark first.</EmptyState>
      )}
    </Dialog>
  )
}

function BookmarkDialog({ there, run, onClose, editor }: DialogProps & { editor: WordEngine }) {
  const names = there.bookmarks.flatMap((b) => ('mark' in b.to ? [b.to.mark] : []))
  const [name, setName] = useState('')
  const known = names.find((n) => n.toLowerCase() === name.toLowerCase())
  const good = /^\p{L}[\p{L}\p{N}_]*$/u.test(name)
  return (
    <Dialog
      title="Bookmark"
      wide
      onClose={onClose}
      save={known ? 'Move here' : 'Add'}
      ready={good}
      onRemove={known ? () => run({ do: 'removeBookmark', name: known }, 'Writan couldn’t remove the bookmark') : undefined}
      onSave={() => run({ do: 'bookmark', name }, 'Writan couldn’t add the bookmark')}
    >
      <TextField label="Name" autoFocus maxLength={40} value={name} onChange={(e) => setName(e.currentTarget.value)} />
      {name && !good && (
        <p className="share-error" role="alert">
          Start it with a letter, and use only letters, digits and underscores.
        </p>
      )}
      {names.length > 0 && (
        <div className="list ed-list reference-items" role="group" aria-label="Bookmarks">
          {names.map((n) => (
            <button key={n} type="button" className={`list-item ${n === known ? 'active' : ''}`} aria-pressed={n === known} onClick={() => setName(n)}>
              <span className="label">{n}</span>
            </button>
          ))}
        </div>
      )}
      {known && (
        <Button
          onClick={() => {
            editor.runAndReveal({ cmd: 'goToBookmark', name: known }, 'top')
            onClose()
          }}
        >
          Go to bookmark
        </Button>
      )}
    </Dialog>
  )
}

function FiguresDialog({ there, run, onClose }: DialogProps) {
  const now = there.figures
  // A caption's label can be written another way than the table has it.
  const plain = (s: string) => s.toLowerCase().replace(/_/g, ' ')
  const start = there.labels.find((l) => now && plain(l.label) === plain(now.label)) ?? there.labels.find((l) => l.captions.length) ?? there.labels[0]
  const [label, setLabel] = useState(start.label)
  const [look, setLook] = useState(now?.look ?? { bare: false, links: true, pages: true, right: true })
  const set = (by: Partial<typeof look>) => setLook({ ...look, ...by })
  return (
    <Dialog
      title={now ? 'Edit table of figures' : 'Table of figures'}
      onClose={onClose}
      save={now ? 'Save' : 'Insert'}
      onRemove={now ? () => run({ do: 'removeFigures' }, 'Writan couldn’t remove the table') : undefined}
      onSave={() => run({ do: 'figures', label, ...look, change: !!now }, 'Writan couldn’t add the table of figures')}
    >
      <SelectField label="Captions" value={label} options={there.labels.map((l) => ({ value: l.label, label: l.label }))} onChange={setLabel} />
      <Checkbox label="Label and number" checked={!look.bare} onChange={(on) => set({ bare: !on })} />
      <Checkbox label="Page numbers" checked={look.pages} onChange={(pages) => set({ pages })} />
      {look.pages && <Checkbox label="Page numbers at the right margin" checked={look.right} onChange={(right) => set({ right })} />}
      <Checkbox label="Link to the captions" checked={look.links} onChange={(links) => set({ links })} />
    </Dialog>
  )
}

const NO_ENTRY: IndexEntry = { levels: [], see: null, range: null, bold: false, italic: false }

function EntryDialog({ there, run, onClose }: DialogProps) {
  const [nth, setNth] = useState(there.entry)
  const now = nth === null ? null : there.entries[nth]
  const [entry, setEntry] = useState<IndexEntry>(now ?? { ...NO_ENTRY, levels: there.selected ? [there.selected] : [] })
  const [all, setAll] = useState(false)
  const set = (by: Partial<IndexEntry>) => setEntry({ ...entry, ...by })
  const [first = '', ...below] = entry.levels
  // Word has one field for all that's below the entry too, with colons between the levels.
  const [under, setUnder] = useState(below.join(':'))
  const pick = (i: number) => {
    setNth(i)
    setEntry(there.entries[i])
    setUnder(there.entries[i].levels.slice(1).join(':'))
  }
  const marks = there.bookmarks.flatMap((b) => ('mark' in b.to ? [b.to.mark] : []))
  const points = entry.see !== null ? 'see' : entry.range !== null ? 'range' : 'page'
  const at = now && { nth, levels: now.levels }
  const levels = [first, ...under.split(':')].map((l) => l.trim()).filter(Boolean)

  return (
    <Dialog
      title={now ? 'Edit index entry' : 'Index entry'}
      wide
      onClose={onClose}
      save={now ? 'Save' : 'Mark'}
      ready={!!first.trim() && entry.see?.trim() !== ''}
      onRemove={now ? () => run({ do: 'removeIndexEntry', entry: at }, 'Writan couldn’t remove the entry') : undefined}
      onSave={() => run({ do: 'indexEntry', ...entry, levels, all: !now && all, change: at }, 'Writan couldn’t mark the entry')}
    >
      <TextField label="Entry" autoFocus maxLength={200} value={first} onChange={(e) => set({ levels: [e.currentTarget.value, ...below] })} />
      <TextField label="Subentry" maxLength={200} value={under} onChange={(e) => setUnder(e.currentTarget.value)} />
      <SelectField
        label="Points to"
        value={points}
        options={[{ value: 'page', label: 'This page' }, ...(marks.length || entry.range ? [{ value: 'range', label: 'A bookmark’s pages' }] : []), { value: 'see', label: 'Another entry' }]}
        onChange={(to) => set({ see: to === 'see' ? 'See ' : null, range: to === 'range' ? marks[0] : null })}
      />
      {entry.range !== null && <SelectField label="Bookmark" value={entry.range} options={(marks.includes(entry.range) ? marks : [entry.range, ...marks]).map((m) => ({ value: m, label: m }))} onChange={(range) => set({ range })} />}
      {entry.see !== null ? (
        <TextField aria-label="Another entry" maxLength={200} value={entry.see} onChange={(e) => set({ see: e.currentTarget.value })} />
      ) : (
        <>
          <Checkbox label="Bold page number" checked={entry.bold} onChange={(bold) => set({ bold })} />
          <Checkbox label="Italic page number" checked={entry.italic} onChange={(italic) => set({ italic })} />
        </>
      )}
      {!now && there.selected && <Checkbox label={`Mark “${there.selected.length > 30 ? `${there.selected.slice(0, 30)}…` : there.selected}” in every paragraph`} checked={all} onChange={setAll} />}
      {there.entries.length > 0 && (
        <div className="list ed-list reference-items" role="group" aria-label="Entries">
          {there.entries.map((e, i) => (
            <button key={i} type="button" className={`list-item ${i === nth ? 'active' : ''}`} aria-pressed={i === nth} onClick={() => pick(i)}>
              <span className="label">{[e.levels.join(' › '), e.see].filter(Boolean).join('. ')}</span>
            </button>
          ))}
        </div>
      )}
    </Dialog>
  )
}

function IndexDialog({ there, run, onClose }: DialogProps) {
  const now = there.index
  const [look, setLook] = useState<IndexLook>(now?.look ?? { columns: 2, runIn: false, right: false, leader: 'dot', headings: false })
  const set = (by: Partial<IndexLook>) => setLook({ ...look, ...by })
  return (
    <Dialog
      title={now ? 'Edit index' : 'Index'}
      onClose={onClose}
      save={now ? 'Save' : 'Insert'}
      onRemove={now ? () => run({ do: 'removeIndex' }, 'Writan couldn’t remove the index') : undefined}
      onSave={() => run({ do: 'index', ...look, change: !!now }, 'Writan couldn’t add the index')}
    >
      <SelectField label="Columns" value={String(look.columns)} options={['1', '2', '3', '4'].map((n) => ({ value: n, label: n }))} onChange={(n) => set({ columns: Number(n) })} />
      <Checkbox label="Letter above its entries" checked={look.headings} onChange={(headings) => set({ headings })} />
      <Checkbox label="Subentries on the same line" checked={look.runIn} onChange={(runIn) => set({ runIn })} />
      <Checkbox label="Page numbers at the right" checked={look.right} onChange={(right) => set({ right })} />
    </Dialog>
  )
}

/** The style sources are cited in. One Writan doesn't have can be changed to one it has. */
export function StyleField({ there, value, onChange }: { there: References; value: string; onChange: (style: string) => void }) {
  const { style, styles } = there.cites
  return <SelectField label="Style" value={value} options={[...(style ? [] : [{ value: '', label: 'As it is' }]), ...styles.map((s) => ({ value: s, label: s }))]} onChange={onChange} />
}

function BibliographyDialog({ there, run, onClose }: DialogProps) {
  const [title, setTitle] = useState('Bibliography')
  const [style, setStyle] = useState(there.cites.style ?? '')
  return (
    <Dialog title="Bibliography" onClose={onClose} save="Insert" ready={!!style && there.cites.sources.length > 0} onSave={() => run({ do: 'bibliography', title, style }, 'Writan couldn’t add the bibliography')}>
      {there.cites.sources.length ? (
        <>
          <SelectField label="Title" value={title} options={[...['Bibliography', 'References', 'Works Cited'].map((t) => ({ value: t, label: t })), { value: '', label: 'None' }]} onChange={setTitle} />
          <StyleField there={there} value={style} onChange={setStyle} />
        </>
      ) : (
        <EmptyState>No sources yet. Add a citation first.</EmptyState>
      )}
    </Dialog>
  )
}
