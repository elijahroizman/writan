import { Baseline, Bold, Italic, PanelBottom, SeparatorHorizontal, Strikethrough, Subscript, Superscript, Underline } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import type React from 'react'
import { Act, ActGrid, BlockRow, ColorButton } from '../blocks'
import { Button, Checkbox, IconButton, NumberField, Section, Segmented, SelectField, Switch, TextField } from '../../components/ui'
import { Dialog } from '../Dialog'
import { useEngineSelector } from '../../engine/selector'
import type { SheetsEngine } from '../../engine/sheets/engine'
import { HEADER_FIELDS, joinSections, sectionsOf, sectionText, type Sections } from '../../engine/sheets/headerCodes'
import type { TextLook } from '../../engine/sheets/runs'
import { lineText, type CommentsAs, type ErrorsAs, type HeaderPicture, type PagePatch, type PageSetup } from '../../engine/sheets/pages'
import { pageEnds, paperKnown, printedSetup } from '../../engine/sheets/setPage'
import { toPngOrJpeg } from '../../lib/images/decode'
import { shrinkPicture } from '../../lib/pictures'
import { pickImages } from '../../lib/platform'
import { HeaderText } from './HeaderText'
import type { RichTextHandle } from '../../engine/sheets/RichText'
import { useTabbedSidebars } from '../../state/settings'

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
  ['Top', 'top', 2],
  ['Bottom', 'bottom', 3],
  ['Left', 'left', 0],
  ['Right', 'right', 1],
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
    let live = true
    void Promise.all([paperKnown, engine.loadCommands().catch(() => {})]).then(() => {
      if (!live || engine.disposed || !engine.commandsHere) return
      timer = window.setTimeout(() => {
        if (engine.disposed) return
        const start = performance.now()
        const ends = pageEnds(engine, sheet)
        took.current = performance.now() - start
        onChange(ends && { sheet, ...ends })
      }, Math.max(200, took.current * 10))
    })
    return () => {
      live = false
      clearTimeout(timer)
    }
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

/** `part` is the paper and scale, or the rest, for the smart sidebar, which has no room for both in one block. */
export function PageFields({ engine, setPage, onBreaksMenu, onHeaders, part }: { engine: SheetsEngine; setPage: SetPage; onBreaksMenu: (x: number, y: number) => void; onHeaders: () => void; part?: 'page' | 'more' }) {
  const tabbed = useTabbedSidebars()
  const { sheet, revision } = useEngineSelector(engine, (e) => ({ sheet: e.state.sheet, revision: e.revision }), { sheet: 0, revision: 0 })
  const [known, setKnown] = useState(false)
  const [loadError, setLoadError] = useState(false)
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    let live = true
    setLoadError(false)
    void Promise.all([paperKnown, engine.loadCommands()]).then(
      () => {
        if (live && !engine.disposed) setKnown(true)
      },
      () => {
        if (live && !engine.disposed) setLoadError(true)
      },
    )
    return () => {
      live = false
    }
  }, [engine, attempt])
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
  if (loadError) {
    return (
      <>
        <p className="ed-empty">Couldn’t load page setup. Check your connection and try again.</p>
        <Button onClick={() => setAttempt((n) => n + 1)}>Retry</Button>
      </>
    )
  }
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
  const noted = note && <p className="ed-empty" role="alert">{note}</p>
  const page = (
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
      {!tabbed && <span className="field-caption">Margins, inches</span>}
      <div className="grid-2" role="group" aria-label="Margins">
        {MARGINS.map(([label, name, i]) => (
          <NumberField key={name} label={tabbed ? label : label[0]} suffix={tabbed ? 'in' : undefined} value={inches(setup.margins[i])} precision={2} step={0.25} min={0} max={48} onCommit={(v) => change({ margins: { [name]: v } })} />
        ))}
      </div>
      {text('Print area', 'Print area', setup.area, 'Whole sheet', 'area')}
    </>
  )
  if (part === 'page')
    return (
      <>
        {page}
        {noted}
      </>
    )
  return (
    <>
      {!part && page}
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
      {noted}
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

const FONTS = ['Arial', 'Calibri', 'Cambria', 'Courier New', 'Georgia', 'Times New Roman', 'Verdana']
/** The largest a new picture starts out, in points: a logo, not a page. */
const PICTURE_ROOM = [180, 60]

/** Reads a picture, no bigger than print needs, as a kind Excel opens. */
async function loadPicture(file: File) {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const type = file.type || file.name
  const made = await shrinkPicture(bytes, type, 1500, 1500).catch(() => null)
  return made && /png|jpeg|gif|bmp|tiff|emf|wmf/.test(made.type) ? made : toPngOrJpeg(bytes, type).catch(() => null)
}

/** A picture in a header, with its bytes when it's new. */
type Picture = HeaderPicture & { bytes?: Uint8Array; type?: string }

/** The headers and footers of a sheet, each in three parts. */
export function HeaderDialog({ engine, setup, name, setPage, onClose }: { engine: SheetsEngine; setup: PageSetup; name: string; setPage: SetPage; onClose: () => void }) {
  const [first, setFirst] = useState(!!setup.texts.first)
  const [even, setEven] = useState(!!setup.texts.even)
  const [page, setPageKind] = useState<(typeof PAGES)[number]['of']>('usual')
  const [texts, setTexts] = useState(() => Object.fromEntries(PAGES.map(({ of }) => [of, storedTexts(setup, of).map(sectionsOf)])) as Record<string, Sections[]>)
  const [pictures, setPictures] = useState<Record<string, Picture>>(setup.texts.pictures)
  const [edges, setEdges] = useState<[number, number]>([inches(setup.margins[4]), inches(setup.margins[5])])
  const [note, setNote] = useState<string | null>(null)
  const [normal] = useState(() => engine.normalFont())
  const fields = useRef<Record<string, RichTextHandle | null>>({})
  /** The part last typed in, which the buttons change, and how its text looks there. */
  const [at, setAt] = useState<[row: number, place: number]>([0, 1])
  const [look, setLook] = useState<TextLook>({})
  const field = () => fields.current[at.join()]

  const put = (row: number, place: number, codes: string) =>
    setTexts((all) => ({ ...all, [page]: all[page].map((s, r) => (r === row ? (s.map((t, p) => (p === place ? codes : t)) as Sections) : s)) }))
  const format = (patch: TextLook) => field()?.format((l) => ({ ...l, ...patch }))
  const placeOf = (of: string, row: number, place: number) => `${'LCR'[place]}${row ? 'F' : 'H'}${of === 'usual' ? '' : of.toUpperCase()}`
  const hasPicture = (codes: string) => sectionText(codes).includes('&[Picture]')
  const addPicture = async () => {
    const file = (await pickImages())[0]
    if (!file) return
    const made = await loadPicture(file)
    if (!made) return setNote('Writan can’t read that picture.')
    const natural = [made.width * 0.75, made.height * 0.75]
    const fits = Math.min(1, PICTURE_ROOM[0] / natural[0], PICTURE_ROOM[1] / natural[1])
    setNote(null)
    setPictures((all) => ({ ...all, [placeOf(page, ...at)]: { media: '', width: natural[0] * fits, height: natural[1] * fits, bytes: made.bytes, type: made.type } }))
    if (!hasPicture(texts[page][at[0]][at[1]])) field()?.insert('&[Picture]')
  }
  const save = () => {
    const patch: PagePatch = { texts: {}, margins: {}, pictures: {} }
    for (const { of, header, footer } of PAGES) {
      const was = storedTexts(setup, of)
      for (const [i, key] of [header, footer].entries()) {
        const now = joinSections(texts[of][i])
        // One that says the same is left as the file has it.
        if (now !== joinSections(sectionsOf(was[i]))) patch.texts![key] = now
        for (const [p, codes] of texts[of][i].entries()) {
          const place = placeOf(of, i, p)
          const [old, picture] = [setup.texts.pictures[place], pictures[place]]
          if (!hasPicture(codes)) {
            if (old) patch.pictures![place] = null
          } else if (picture && picture !== old) {
            const media = picture.bytes ? engine.doc.addHeaderPicture(picture.type!, picture.bytes) : picture.media
            patch.pictures![place] = { media, width: picture.width, height: picture.height }
          }
        }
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
  const show = (kind: (typeof PAGES)[number]['of']) => {
    setPageKind(kind)
    setAt([0, 1])
    setLook({})
  }
  const toggle = (kind: 'first' | 'even', on: boolean) => {
    ;(kind === 'first' ? setFirst : setEven)(on)
    show(on ? kind : 'usual')
  }
  const own = pictures[placeOf(page, ...at)]
  const picture = own && hasPicture(texts[page][at[0]][at[1]]) ? own : null
  /** Both ways at once, as a picture keeps its shape. */
  const resize = (side: 'width' | 'height', length: number) => {
    if (!picture || !(length > 0)) return
    const by = (length * 72) / picture[side]
    setPictures((all) => ({ ...all, [placeOf(page, ...at)]: { ...picture, width: picture.width * by, height: picture.height * by } }))
  }
  // What's selected in the text stays so while its look changes.
  const keep = (e: React.MouseEvent) => e.preventDefault()
  const font = look.font ?? normal.name
  return (
    <Dialog title={`Header and footer of ${name}`} size="large" save="Done" enter={false} ownKeys onClose={onClose} onSave={save}>
      {kinds.length > 1 && <Segmented value={page} options={kinds} onChange={show} />}
      <div className="header-look">
        <SelectField value={font} options={[...new Set([font, normal.name, ...FONTS])].map((f) => ({ value: f, label: f }))} onChange={(f) => format({ font: f === normal.name ? undefined : f })} />
        <NumberField label={<span className="sr-label">Font size</span>} value={look.size ?? normal.size} step={1} min={1} max={409} onCommit={(v) => format({ size: Math.round(v) === normal.size ? undefined : Math.round(v) })} />
        <div className="header-tools" onMouseDown={keep}>
          <IconButton label="Bold" active={!!look.bold} onClick={() => format({ bold: !look.bold })}>
            <Bold size={15} />
          </IconButton>
          <IconButton label="Italic" active={!!look.italic} onClick={() => format({ italic: !look.italic })}>
            <Italic size={15} />
          </IconButton>
          <IconButton label="Underline" active={!!look.underline} onClick={() => format({ underline: look.underline ? undefined : 'single' })}>
            <Underline size={15} />
          </IconButton>
          <IconButton label="Strikethrough" active={!!look.strike} onClick={() => format({ strike: !look.strike })}>
            <Strikethrough size={15} />
          </IconButton>
          <IconButton label="Superscript" active={look.vert === 'super'} onClick={() => format({ vert: look.vert === 'super' ? undefined : 'super' })}>
            <Superscript size={15} />
          </IconButton>
          <IconButton label="Subscript" active={look.vert === 'sub'} onClick={() => format({ vert: look.vert === 'sub' ? undefined : 'sub' })}>
            <Subscript size={15} />
          </IconButton>
        </div>
        <ColorButton value={look.color?.length === 6 && !/[+-]/.test(look.color) ? `#${look.color}` : null} label="Text color" icon={<Baseline size={15} />} onChange={(hex) => format({ color: hex.replace('#', '').slice(0, 6).toUpperCase() })} />
      </div>
      {['Header', 'Footer'].map((label, row) => (
        <div className="header-row" key={label}>
          <span className="field-caption">{label}</span>
          <div className="header-parts">
            {PLACES.map((place, p) => (
              <div className="field header-part" key={`${page}-${place}`}>
                <HeaderText
                  codes={texts[page][row][p]}
                  normal={normal.size}
                  label={`${label}, ${place.toLowerCase()}`}
                  placeholder={place}
                  handle={(h) => void (fields.current[`${row},${p}`] = h)}
                  onChange={(codes) => put(row, p, codes)}
                  onSelect={(l) => {
                    setAt([row, p])
                    setLook(l)
                  }}
                />
              </div>
            ))}
          </div>
        </div>
      ))}
      <div className="header-fields" role="group" aria-label="Insert" onMouseDown={keep}>
        {HEADER_FIELDS.map((f) => (
          <Button key={f.name} onClick={() => field()?.insert(`&[${f.name}]`)}>
            {f.label}
          </Button>
        ))}
        <Button onClick={() => void addPicture()}>Picture…</Button>
      </div>
      {picture && (
        <>
          <span className="field-caption">Picture, inches</span>
          <div className="grid-2">
            <NumberField label="W" value={inches(picture.width)} precision={2} step={0.25} min={0.05} max={48} onCommit={(v) => resize('width', v)} />
            <NumberField label="H" value={inches(picture.height)} precision={2} step={0.25} min={0.05} max={48} onCommit={(v) => resize('height', v)} />
          </div>
        </>
      )}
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
    </Dialog>
  )
}
