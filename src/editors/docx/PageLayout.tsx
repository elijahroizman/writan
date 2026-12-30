// The inspector's Page and Header sections.

import { Droplet, FoldVertical, Hash, PanelBottom, PanelTop, Trash2 } from 'lucide-react'
import { Fragment, type ReactNode, useState } from 'react'
import { Button, Checkbox, NumberField, Section, Segmented, SelectField } from '../../components/ui'
import { type PageSetup, useDocxEditor, usePageSetup, useWordSelector } from '../../engine/word/react'
import { withKeys } from '../../state/shortcuts'
import { Act, ActGrid } from '../blocks'
import { BreakMenu, SECTION_STARTS as STARTS } from './BreakMenu'
import { TWIPS_PER_INCH } from './fields'
import { changeLayout } from './useCommands'

export { BreakMenu }

const PAPER: Record<string, [number, number]> = {
  letter: [12240, 15840],
  a4: [11906, 16838],
  legal: [12240, 20160],
  a5: [8391, 11906],
}

/** The narrowest column, in twips: half an inch. */
const NARROWEST = 720

/** Shown while a header or footer is open: which pages it's on, page numbers, and the way back to the text. */
export function HeaderFooterSection({ position }: { position: 'header' | 'footer' }) {
  const editor = useDocxEditor()
  const { pageSetup } = usePageSetup()
  const run = (command: Record<string, unknown> & { cmd: string }) => {
    editor?.run(command)
    editor?.focus()
  }
  const button = (label: ReactNode, command: Record<string, unknown> & { cmd: string }, variant?: 'primary' | 'danger') => (
    <Button variant={variant} disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => run(command)}>
      {label}
    </Button>
  )
  const pages = pageSetup?.header?.pages
  const title = position === 'header' ? 'Header' : 'Footer'
  return (
    <Section title={pages === 'first' ? `First page ${position}` : pages === 'even' ? `Even page ${position}` : pageSetup?.evenPages ? `Odd page ${position}` : title}>
      <div className="grid-2">
        {button(
          <>
            <Hash size={14} /> Page number
          </>,
          { cmd: 'pageField', field: 'PAGE' },
        )}
        {button('1 of N', { cmd: 'pageField', field: 'PAGE_X_OF_Y' })}
        {button(
          <>
            <Trash2 size={14} /> Remove
          </>,
          { cmd: 'removeHeaderFooter' },
          'danger',
        )}
        {button('Done', { cmd: 'exitHeaderFooter' }, 'primary')}
      </div>
      {pageSetup && (
        <>
          <Checkbox label="Different first page" checked={pageSetup.firstPage} onChange={(on) => changeLayout(editor, { change: 'firstPage', to: 'section', on })} />
          <Checkbox label="Different odd and even pages" checked={pageSetup.evenPages} onChange={(on) => changeLayout(editor, { change: 'evenPages', on })} />
          {pageSetup.header && pageSetup.header.linked !== null && (
            <Checkbox label="Same as previous section" checked={pageSetup.header.linked} onChange={(on) => changeLayout(editor, { change: 'linked', on })} />
          )}
        </>
      )}
    </Section>
  )
}

const PAPERS = [
  { value: 'letter', label: 'US Letter' },
  { value: 'a4', label: 'A4' },
  { value: 'legal', label: 'US Legal' },
  { value: 'a5', label: 'A5' },
]
const ORIENTATIONS = [
  { value: 'portrait' as const, label: 'Portrait' },
  { value: 'landscape' as const, label: 'Landscape' },
]

/** The paper, its direction and the margins, which `apply` changes. */
function PaperFields({ setup, disabled, apply }: { setup: PageSetup; disabled: boolean; apply: (page: Record<string, number | boolean>) => void }) {
  const editor = useDocxEditor()
  const [short, long] = [Math.min(setup.pageWidthTwips, setup.pageHeightTwips), Math.max(setup.pageWidthTwips, setup.pageHeightTwips)]
  const paper = Object.entries(PAPER).find(([, [w, h]]) => Math.abs(w - short) < 40 && Math.abs(h - long) < 40)?.[0] ?? null
  const margin = (label: string, side: 'top' | 'bottom' | 'left' | 'right') => (
    <NumberField label={label} suffix="in" value={setup.marginsTwips[side] / TWIPS_PER_INCH} precision={2} step={0.25} min={0} disabled={disabled} onCommit={(v) => apply({ [side]: Math.round(v * TWIPS_PER_INCH) })} />
  )
  return (
    <>
      <div className="grid-1">
        {/* Each section keeps its orientation (crates/office-word/src/sections.rs set_paper). */}
        <SelectField label="Paper" value={paper} placeholder="Custom" disabled={disabled} options={PAPERS} onChange={(v) => apply({ widthTwips: PAPER[v][0], heightTwips: PAPER[v][1] })} onPicked={() => editor?.focus()} />
        <Segmented value={setup.orientation} disabled={disabled} onChange={(o) => o !== setup.orientation && apply({ landscape: o === 'landscape' })} options={ORIENTATIONS} />
      </div>
      <div className="grid-2" role="group" aria-label="Margins">
        {margin('Top', 'top')}
        {margin('Bottom', 'bottom')}
        {margin('Left', 'left')}
        {margin('Right', 'right')}
      </div>
    </>
  )
}

/** What people change most about the page. In a document with sections it's for the one with the caret. */
export function PageShortSection({ onHeaderFooter }: { onHeaderFooter: (position: 'header' | 'footer') => void }) {
  const editor = useDocxEditor()
  const { pageSetup, isEnabled } = usePageSetup()
  if (!pageSetup) return null
  const several = pageSetup.sections > 1
  return (
    <Section
      title="Page"
      actions={several && <span className="block-count">{`Section ${pageSetup.section + 1} of ${pageSetup.sections}`}</span>}
    >
      <PaperFields setup={pageSetup} disabled={!isEnabled} apply={(page) => changeLayout(editor, { change: 'page', to: several ? 'section' : 'all', page })} />
      <HeaderFooterActs onHeaderFooter={onHeaderFooter} />
    </Section>
  )
}

function HeaderFooterActs({ onHeaderFooter }: { onHeaderFooter: (position: 'header' | 'footer') => void }) {
  const editor = useDocxEditor()
  return (
    <ActGrid>
      <Act icon={<PanelTop size={15} />} label="Header" title={withKeys('Header on this page', 'docx.header')} disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => onHeaderFooter('header')} />
      <Act icon={<PanelBottom size={15} />} label="Footer" title={withKeys('Footer on this page', 'docx.footer')} disabled={!editor} onMouseDown={(e) => e.preventDefault()} onClick={() => onHeaderFooter('footer')} />
    </ActGrid>
  )
}

/** The paper, margins, columns and watermark, for a section, the selected text or the whole document. */
export function PageSection({ onWatermark, onHeaderFooter }: { onWatermark: () => void; onHeaderFooter: (position: 'header' | 'footer') => void }) {
  const editor = useDocxEditor()
  const { pageSetup, isEnabled } = usePageSetup()
  const selected = useWordSelector((e) => e.state.hasSelection && !e.state.headerFooter, false)
  const [picked, setPicked] = useState<string | null>(null)
  if (!pageSetup) return null
  const several = pageSetup.sections > 1
  const scopes = [
    ...(selected ? [{ value: 'text', label: 'Selected text' }] : []),
    ...(several ? [{ value: 'section', label: 'This section' }] : []),
    { value: 'all', label: 'Whole document' },
  ]
  const to = scopes.some((s) => s.value === picked) ? picked! : several ? 'section' : 'all'
  const apply = (page: Record<string, number | boolean>) => changeLayout(editor, { change: 'page', to, page })

  return (
    <Section title="Page" actions={several && <span className="block-count">{`Section ${pageSetup.section + 1} of ${pageSetup.sections}`}</span>}>
      {scopes.length > 1 && <SelectField label="Apply to" value={to} disabled={!isEnabled} options={scopes} onChange={setPicked} />}
      <PaperFields setup={pageSetup} disabled={!isEnabled} apply={apply} />
      <HeaderFooterActs onHeaderFooter={onHeaderFooter} />
      <Columns setup={pageSetup} disabled={!isEnabled} set={(columns) => changeLayout(editor, { change: 'columns', to, ...columns })} />
      {pageSetup.section > 0 && (
        <>
          <SelectField
            label="Section starts on"
            value={pageSetup.start}
            placeholder="New column"
            disabled={!isEnabled}
            options={STARTS}
            onChange={(start) => changeLayout(editor, { change: 'start', start })}
            onPicked={() => editor?.focus()}
          />
          <Button disabled={!isEnabled} title="Join this section to the one before it" onMouseDown={(e) => e.preventDefault()} onClick={() => changeLayout(editor, { change: 'removeBreak' })}>
            <FoldVertical size={14} /> Remove section break
          </Button>
        </>
      )}
      <Button disabled={!editor} title={withKeys('Words or a picture behind the text of every page', 'docx.watermark')} onMouseDown={(e) => e.preventDefault()} onClick={onWatermark}>
        <Droplet size={14} /> Watermark
      </Button>
    </Section>
  )
}

interface ColumnsChange {
  count: number
  space?: number
  line?: boolean
  /** Each one's width and the space after it, when they aren't alike. */
  widths?: [number, number][]
}

function Columns({ setup, disabled, set }: { setup: PageSetup; disabled: boolean; set: (columns: ColumnsChange) => void }) {
  const { count, spaceTwips: space, line, widthsTwips: widths } = setup.columns
  // (A file can have widths for other than its columns.)
  const own = count > 1 && widths.length === count
  const inches = (label: string, value: number, onCommit: (twips: number) => void) => (
    <NumberField label={label} value={value / TWIPS_PER_INCH} precision={2} step={0.1} min={0} max={22} disabled={disabled} onCommit={(v) => onCommit(Math.round(v * TWIPS_PER_INCH))} />
  )
  const alike = (): [number, number][] => {
    const room = setup.pageWidthTwips - setup.marginsTwips.left - setup.marginsTwips.right
    const width = Math.max(NARROWEST, Math.floor((room - space * (count - 1)) / count))
    return Array.from({ length: count }, (_, i) => [width, i < count - 1 ? space : 0])
  }
  // What one gets, the column beside it gives, so they still fill the page.
  const resize = (at: number, part: 0 | 1, to: number) => {
    const next = widths.map((c) => [...c] as [number, number])
    const other = at + 1 < count ? at + 1 : at - 1
    const by = Math.min(to - next[at][part], next[other][0] - NARROWEST)
    next[at][part] = Math.max(part === 0 ? NARROWEST : 0, next[at][part] + by)
    next[other][0] -= next[at][part] - widths[at][part]
    set({ count, widths: next })
  }
  return (
    <>
      <div className="grid-2">
        <NumberField label="Columns" value={count} min={1} max={45} disabled={disabled} onCommit={(count) => set({ count })} />
        {count > 1 && !own && inches('Space', space, (space) => set({ count, space }))}
      </div>
      {own && (
        <div className="grid-2">
          {widths.map(([width, after], i) => (
            <Fragment key={i}>
              {inches(`Width ${i + 1}`, width, (v) => resize(i, 0, v))}
              {i < count - 1 && inches('Space', after, (v) => resize(i, 1, v))}
            </Fragment>
          ))}
        </div>
      )}
      {count > 1 && (
        <>
          <Checkbox label="Equal column width" checked={!own} disabled={disabled} onChange={(on) => set({ count, widths: on ? [] : alike() })} />
          <Checkbox label="Line between columns" checked={line} disabled={disabled} onChange={(line) => set({ count, line, widths })} />
        </>
      )}
    </>
  )
}
