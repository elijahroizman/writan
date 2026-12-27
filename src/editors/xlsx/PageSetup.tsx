import { PanelBottom, SeparatorHorizontal } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import type React from 'react'
import { Act, ActGrid, BlockRow } from '../blocks'
import { Button, Checkbox, Modal, NumberField, Section, Segmented, SelectField, Switch, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { SheetsEngine } from '../../engine/sheets/engine'
import { HEADER_FIELDS, joinSections, sectionsOf, sectionText, withText, type Sections } from '../../engine/sheets/headerCodes'
import { lineText, type CommentsAs, type ErrorsAs, type PagePatch, type PageSetup } from '../../engine/sheets/pages'
import { pageEnds, paperKnown, printedSetup } from '../../engine/sheets/setPage'

/** Changes the open sheet's page setup. Says why when it can't. */
export type SetPage = (patch: PagePatch) => string | null

const PAPERS = [
  { value: '1', label: 'US Letter' },
  { value: '5', label: 'US Legal' },
  { value: '3', label: 'Tabloid' },
  { value: '7', label: 'Executive' },
  { value: '8', label: 'A3' },
  { value: '9', label: 'A4' },
  { value: '11', label: 'A5' },
  { value: '12', label: 'B4 (JIS)' },
  { value: '13', label: 'B5 (JIS)' },
]
const FITS = [
  { value: 'percent', label: 'Scale by percent' },
  { value: '1,1', label: 'Fit sheet on one page' },
  { value: '1,0', label: 'Fit all columns on one page' },
  { value: '0,1', label: 'Fit all rows on one page' },
]
const MARGINS = [
  ['T', 'top', 2],
  ['B', 'bottom', 3],
  ['L', 'left', 0],
  ['R', 'right', 1],
] as const

const ERRORS: { value: ErrorsAs; label: string }[] = [
  { value: 'shown', label: 'As shown' },
  { value: 'blank', label: 'Blank' },
  { value: 'dashes', label: '--' },
  { value: 'notAvailable', label: '#N/A' },
]
const COMMENTS: { value: CommentsAs; label: string }[] = [
  { value: 'none', label: 'None' },
  { value: 'atEnd', label: 'At end of sheet' },
  { value: 'onSheet', label: 'Notes that always show' },
]

const inches = (pt: number) => pt / 72

export interface PageEnds {
  sheet: number
  rows: number[]
  cols: number[]
}

/** Works out where the open sheet's pages end, again after each change to it, once nothing has changed for a while. */
export function PageEndsWatch({ engine, onChange }: { engine: SheetsEngine; onChange: (ends: PageEnds | null) => void }) {
  const { sheet, revision } = useEngineSelector(engine, (e) => ({ sheet: e.state.sheet, revision: e.revision }), { sheet: 0, revision: 0 })
  // It looks at all of a sheet's cells, so the longer that takes, the less often.
  const took = useRef(0)
  useEffect(() => {
    let timer = 0
    void paperKnown.then(() => {
      timer = window.setTimeout(() => {
        if (engine.disposed) return
        const start = performance.now()
        const ends = pageEnds(engine, sheet)
        took.current = performance.now() - start
        onChange(ends && { sheet, ...ends })
      }, Math.max(200, took.current * 10))
    })
    return () => clearTimeout(timer)
  }, [engine, sheet, revision, onChange])
  return null
}

export const PageSetupSection = memo(function PageSetupSection(props: { engine: SheetsEngine; setPage: SetPage; onBreaksMenu: (x: number, y: number) => void; onHeaders: () => void }) {
  return (
    <Section title="Page setup" collapsible defaultOpen={false}>
      <PageFields {...props} />
    </Section>
  )
})

function PageFields({ engine, setPage, onBreaksMenu, onHeaders }: { engine: SheetsEngine; setPage: SetPage; onBreaksMenu: (x: number, y: number) => void; onHeaders: () => void }) {
  const { sheet, revision } = useEngineSelector(engine, (e) => ({ sheet: e.state.sheet, revision: e.revision }), { sheet: 0, revision: 0 })
  const [known, setKnown] = useState(false)
  useEffect(() => void paperKnown.then(() => setKnown(true)), [])
  const [setup, setSetup] = useState<PageSetup | null>(null)
  const shown = useRef(-1)
  // Working out how large a sheet prints looks at all its cells, so not on every key.
  useEffect(() => {
    if (!known || engine.disposed) return
    const read = () => {
      if (engine.disposed) return
      shown.current = sheet
      setSetup(printedSetup(engine, sheet))
    }
    const own = engine.pageSetup(sheet)
    if (shown.current !== sheet || (own.own && !own.fit)) return read()
    const timer = setTimeout(read, 200)
    return () => clearTimeout(timer)
  }, [engine, sheet, revision, known])
  const [note, setNote] = useState<string | null>(null)
  useEffect(() => setNote(null), [sheet])
  if (!setup) return null

  const change = (patch: PagePatch) => setNote(setPage(patch))
  /** A field with text the engine reads, which is put back when it can't. */
  const text = (label: string, name: string, value: string, placeholder: string, key: 'area' | 'titleRows' | 'titleCols') => (
    <TextField
      key={`${key}-${sheet}-${value}`}
      label={label}
      aria-label={name}
      defaultValue={value}
      placeholder={placeholder}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Escape') e.currentTarget.value = value
        if (e.key === 'Enter' || e.key === 'Escape') e.currentTarget.blur()
      }}
      onBlur={(e) => {
        const typed = e.currentTarget.value.trim()
        if (typed === value) return
        const why = setPage({ [key]: typed })
        setNote(why)
        if (why) e.currentTarget.value = value
      }}
    />
  )
  const { fit } = setup
  const fitted = fit?.join() ?? 'percent'
  const flag = (label: string, checked: boolean, patch: (on: boolean) => PagePatch) => <BlockRow end={<Switch label={label} checked={checked} onChange={(on) => change(patch(on))} />}>{label}</BlockRow>
  return (
    <>
      <div className="grid-1">
        <SelectField value={setup.paperCode === null ? null : String(setup.paperCode)} placeholder="Custom" options={PAPERS} onChange={(v) => change({ paper: Number(v) })} />
        <Segmented
          value={setup.landscape ? 'landscape' : 'portrait'}
          onChange={(v) => change({ landscape: v === 'landscape' })}
          options={[
            { value: 'portrait', label: 'Portrait' },
            { value: 'landscape', label: 'Landscape' },
          ]}
        />
        <SelectField
          value={FITS.some((f) => f.value === fitted) ? fitted : null}
          placeholder="Fit to pages"
          options={FITS}
          onChange={(v) => change(v === 'percent' ? { scale: setup.percent ?? setup.scale } : { fit: v.split(',').map(Number) as [number, number] })}
        />
      </div>
      {fit ? (
        <div className="grid-2">
          <NumberField label="Wide" value={fit[0] || null} min={0} max={32767} onCommit={(v) => change({ fit: [Math.round(v), fit[1]] })} />
          <NumberField label="Tall" value={fit[1] || null} min={0} max={32767} onCommit={(v) => change({ fit: [fit[0], Math.round(v)] })} />
        </div>
      ) : (
        <NumberField label="Scale" value={setup.scale} suffix="%" min={10} max={400} step={5} onCommit={(v) => change({ scale: v })} />
      )}
      <span className="field-caption">Margins, inches</span>
      <div className="grid-2">
        {MARGINS.map(([label, name, i]) => (
          <NumberField key={name} label={label} value={inches(setup.margins[i])} precision={2} step={0.25} min={0} max={48} onCommit={(v) => change({ margins: { [name]: v } })} />
        ))}
      </div>
      {text('Print area', 'Print area', setup.area, 'Whole sheet', 'area')}
      <span className="field-caption">Repeat on each page</span>
      <div className="grid-2">
        {text('Rows', 'Rows to repeat', lineText(setup.titleRows, true), 'None', 'titleRows')}
        {text('Cols', 'Columns to repeat', lineText(setup.titleCols, false), 'None', 'titleCols')}
      </div>
      <ActGrid columns={1}>
        <Act
          icon={<SeparatorHorizontal size={15} />}
          label="Page breaks"
          aria-haspopup="menu"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onBreaksMenu(r.left, r.bottom + 4)
          }}
        />
        <Act icon={<PanelBottom size={15} />} label="Header and footer…" onClick={onHeaders} />
      </ActGrid>
      <div>
        {flag('Gridlines', setup.gridlines, (gridlines) => ({ gridlines }))}
        {flag('Row and column headings', setup.headings, (headings) => ({ headings }))}
        {flag('Black and white', setup.blackAndWhite, (blackAndWhite) => ({ blackAndWhite }))}
        {flag('Draft quality', setup.draft, (draft) => ({ draft }))}
        {flag('Center across the page', setup.centered[0], (centerAcross) => ({ centerAcross }))}
        {flag('Center down the page', setup.centered[1], (centerDown) => ({ centerDown }))}
      </div>
      <SelectField label="Comments" value={setup.comments} options={COMMENTS} onChange={(comments) => change({ comments: comments as CommentsAs })} />
      <SelectField label="Errors" value={setup.errors} options={ERRORS} onChange={(errors) => change({ errors: errors as ErrorsAs })} />
      <SelectField
        label="Order"
        value={setup.overThenDown ? 'over' : 'down'}
        options={[
          { value: 'down', label: 'Down, then over' },
          { value: 'over', label: 'Over, then down' },
        ]}
        onChange={(v) => change({ overThenDown: v === 'over' })}
      />
      <NumberField label="First page number" value={setup.firstPage} min={0} max={32767} onCommit={(v) => change({ firstPage: Math.round(v) })} />
      {note && <p className="ed-empty" role="alert">{note}</p>}
    </>
  )
}

const PAGES = [
  { of: 'usual', header: 'oddHeader', footer: 'oddFooter' },
  { of: 'first', header: 'firstHeader', footer: 'firstFooter' },
  { of: 'even', header: 'evenHeader', footer: 'evenFooter' },
] as const
/** What the file has for a page's header and footer, though it may be off. */
const storedTexts = ({ texts }: PageSetup, of: (typeof PAGES)[number]['of']) => (of === 'usual' ? texts.usual : texts.kept[of === 'first' ? 0 : 1])
const PLACES = ['Left', 'Center', 'Right']

/** The headers and footers of a sheet, each in three parts. */
export function HeaderDialog({ setup, name, setPage, onClose }: { setup: PageSetup; name: string; setPage: SetPage; onClose: () => void }) {
  const [first, setFirst] = useState(!!setup.texts.first)
  const [even, setEven] = useState(!!setup.texts.even)
  const [page, setPageKind] = useState<(typeof PAGES)[number]['of']>('usual')
  const [texts, setTexts] = useState(() => Object.fromEntries(PAGES.map(({ of }) => [of, storedTexts(setup, of).map(sectionsOf)])) as Record<string, Sections[]>)
  const [edges, setEdges] = useState<[number, number]>([inches(setup.margins[4]), inches(setup.margins[5])])
  const [note, setNote] = useState<string | null>(null)
  /** Where the next field goes: the text last typed in. */
  const last = useRef<{ row: number; place: number; el: HTMLTextAreaElement } | null>(null)

  const put = (row: number, place: number, text: string) =>
    setTexts((all) => ({ ...all, [page]: all[page].map((s, r) => (r === row ? (s.map((t, p) => (p === place ? withText(t, text) : t)) as Sections) : s)) }))
  const insert = (field: string) => {
    const at = last.current
    const [row, place] = at ? [at.row, at.place] : [0, 1]
    const el = at?.el.isConnected ? at.el : document.querySelector<HTMLTextAreaElement>('.header-dialog textarea[data-at="0,1"]')!
    const [from, to] = [el.selectionStart, el.selectionEnd]
    put(row, place, `${el.value.slice(0, from)}&[${field}]${el.value.slice(to)}`)
    requestAnimationFrame(() => {
      el.focus()
      el.selectionStart = el.selectionEnd = from + field.length + 3
    })
  }
  const save = () => {
    const patch: PagePatch = { texts: {}, margins: {} }
    for (const { of, header, footer } of PAGES) {
      const was = storedTexts(setup, of)
      for (const [i, key] of [header, footer].entries()) {
        const now = joinSections(texts[of][i])
        // One that says the same is left as the file has it.
        if (now !== joinSections(sectionsOf(was[i]))) patch.texts![key] = now
      }
    }
    if (first !== !!setup.texts.first) patch.differentFirst = first
    if (even !== !!setup.texts.even) patch.differentEven = even
    if (edges[0] !== inches(setup.margins[4])) patch.margins!.header = edges[0]
    if (edges[1] !== inches(setup.margins[5])) patch.margins!.footer = edges[1]
    const why = setPage(patch)
    if (why) setNote(why)
    else onClose()
  }
  const kinds = [{ value: 'usual' as const, label: even ? 'Odd pages' : first ? 'Other pages' : 'All pages' }, ...(first ? [{ value: 'first' as const, label: 'First page' }] : []), ...(even ? [{ value: 'even' as const, label: 'Even pages' }] : [])]
  const toggle = (kind: 'first' | 'even', on: boolean) => {
    ;(kind === 'first' ? setFirst : setEven)(on)
    setPageKind(on ? kind : 'usual')
    last.current = null
  }
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div className="sort-dialog header-dialog" role="dialog" aria-modal="true" aria-label="Header and footer" onKeyDown={(e: React.KeyboardEvent) => e.key !== 'Escape' && e.key !== 'Tab' && e.stopPropagation()}>
        <h2>Header and footer of {name}</h2>
        {kinds.length > 1 && (
          <Segmented
            value={page}
            options={kinds}
            onChange={(v) => {
              last.current = null
              setPageKind(v)
            }}
          />
        )}
        {['Header', 'Footer'].map((label, row) => (
          <div className="header-row" key={label}>
            <span className="field-caption">{label}</span>
            <div className="header-parts">
              {PLACES.map((place, p) => (
                <label className="field header-part" key={`${page}-${place}`}>
                  <textarea
                    rows={2}
                    data-at={`${row},${p}`}
                    aria-label={`${label}, ${place.toLowerCase()}`}
                    placeholder={place}
                    spellCheck={false}
                    value={sectionText(texts[page][row][p])}
                    onFocus={(e) => (last.current = { row, place: p, el: e.currentTarget })}
                    onChange={(e) => put(row, p, e.currentTarget.value)}
                  />
                </label>
              ))}
            </div>
          </div>
        ))}
        <div className="header-fields" role="group" aria-label="Insert">
          {HEADER_FIELDS.map((f) => (
            // The text being typed keeps the caret.
            <Button key={f.name} onMouseDown={(e) => e.preventDefault()} onClick={() => insert(f.name)}>
              {f.label}
            </Button>
          ))}
        </div>
        <div className="header-options">
          <Checkbox checked={first} onChange={(on) => toggle('first', on)} label="Different first page" />
          <Checkbox checked={even} onChange={(on) => toggle('even', on)} label="Different odd and even pages" />
        </div>
        <span className="field-caption">From the edge of the page, inches</span>
        <div className="grid-2">
          <NumberField label="Header" value={edges[0]} precision={2} step={0.25} min={0} max={48} onCommit={(v) => setEdges([v, edges[1]])} />
          <NumberField label="Footer" value={edges[1]} precision={2} step={0.25} min={0} max={48} onCommit={(v) => setEdges([edges[0], v])} />
        </div>
        {note && <p className="ed-empty" role="alert">{note}</p>}
        <div className="filter-buttons">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" onClick={save}>Done</Button>
        </div>
      </div>
    </Modal>
  )
}
