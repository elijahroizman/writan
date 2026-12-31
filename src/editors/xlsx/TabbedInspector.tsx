// Excel’s inspector with the tabs that Labs turns on. The one without them is in SheetEditor.tsx.

import { AlignCenter, AlignLeft, AlignRight, AlignVerticalJustifyCenter, AlignVerticalJustifyEnd, AlignVerticalJustifyStart, ArrowDownAZ, ArrowDownToLine, ArrowDownZA, ArrowLeftToLine, ArrowRightToLine, ArrowUpDown, ArrowUpToLine, Bold, ChartColumn, Funnel, FunnelX, Grid2x2, Image as ImageIcon, Italic, Link, ListTree, Merge, MessageSquarePlus, RotateCw, Shapes as ShapesIcon, Sheet, Shrink, Snowflake, Strikethrough, Subscript, Superscript, Table2, Type, Underline, WrapText } from 'lucide-react'
import { memo, useMemo, useRef } from 'react'
import { CheckSection } from '../../check/CheckSection'
import { ColorField, IconButton, NumberField, Section, SelectField } from '../../components/ui'
import type { FillLook } from '../../engine/looks'
import { useEngineSelector } from '../../engine/selector'
import { cellFill, fillPatch, SheetsEngine } from '../../engine/sheets/engine'
import type { TextLook } from '../../engine/sheets/runs'
import type { SparkOp } from '../../engine/sheets/sparks'
import { showDialog } from '../../lib/dialogs'
import { keyLabel } from '../../lib/keys'
import { preloadable } from '../../lib/preloadable'
import type { ThemeColors } from '../../lib/themeColors'
import { withKeys } from '../../state/shortcuts'
import type { Moment } from '../smart/choose'
import { useSettings } from '../../state/settings'
import { Act, ActGrid, ColorDots, FormatPainter, InsertBlock, TabbedBlocks, TEXT_COLORS, Tools } from '../blocks'
import type { CommentActions, DraftComment } from './CommentsPanel'
import { LinkSection } from './LinkPanel'
import type { SetPage } from './PageSetup'
import type { PivotActions } from './PivotPanel'
import { BORDER_LINES, CELL_FILL_KINDS, CellNumberFormatSection, CommentsSectionShell, ConditionalSectionShell, DeleteLinesActs, EncodingSection, HideLinesActs, PageSetupSectionShell, SheetMetaSection, ValidationSectionShell } from './SheetEditor'
import type { SortFilterActions } from './SortFilter'
import { FONTS } from './fonts'

const SparkPanel = preloadable(() => import('./SparkPanel'))
const PivotPanel = preloadable(() => import('./PivotPanel'))
const LazyTableStyle = preloadable(() => import('./TabbedTables').then((m) => ({ default: m.TableStyle })))
const LazyTableOptions = preloadable(() => import('./TabbedTables').then((m) => ({ default: m.TableOptions })))
const LazyTableAltText = preloadable(() => import('./TabbedTables').then((m) => ({ default: m.TableAltText })))
const LazyFillFields = preloadable(() => import('../shapes/LookFields').then((m) => ({ default: m.FillFields })))

const AT_START: Moment = { sel: 'cell', in: 'none', para: 'empty' }
/** What's selected and where, for the smart sidebar. */
function momentOf(e: SheetsEngine): Moment {
  const { r0, c0, r1, c1 } = e.range
  const { rows, cols, filters } = e.geometryOf(e.state.sheet).info
  const cell = e.cell
  const [row, col] = e.state.focus
  const text = cell?.input ?? ''
  const all = [r1 - r0 >= rows - 1, c1 - c0 >= cols - 1]
  return {
    sel: all[0] && all[1] ? 'all' : all[0] ? 'column' : all[1] ? 'row' : r0 !== r1 || c0 !== c1 ? 'range' : 'cell',
    in: e.pivotAt() ? 'pivot' : cell?.spark ? 'sparkline' : cell?.table ? 'table' : filters?.some((f) => row >= f.row && row <= f.r1 && col >= f.c0 && col <= f.c1) ? 'filtered' : 'none',
    para: cell?.link ? 'link' : !text ? 'empty' : text.startsWith('=') ? 'formula' : /[ymdh]/i.test((cell?.numberFormat ?? '').replace(/"[^"]*"|\[[^\]]*\]|General/gi, '')) ? 'date' : text !== '' && !Number.isNaN(Number(text.replace(/[,%$€£]/g, ''))) ? 'number' : row === 0 || row === filters?.find((f) => col >= f.c0 && col <= f.c1)?.row ? 'header' : 'text',
  }
}

export const SheetInspector = memo(function SheetInspector({
  engine,
  path,
  object,
  chartNote,
  onPickPictures,
  onOpenShapeMenu,
  onTextBox,
  onSparks,
  onFormat,
  onRun,
  onOpenChartTypeMenu,
  onOpenFreezeMenu,
  setPage,
  onBreaksMenu,
  onGroupMenu,
  onHeaders,
  sortFilter,
  pivots,
  onMerge,
  onOpenBordersMenu,
  letterLook,
  draftComment,
  noteAsked,
  comments,
  linkAsked,
  onAskLink,
  onCancelLink,
  links,
}: {
  engine: SheetsEngine
  path: string | null
  /** The controls of the chart, shapes or slicer selected on the sheet. */
  object: React.ReactNode
  chartNote: string | null
  onPickPictures: () => void
  onOpenShapeMenu: (x: number, y: number) => void
  onTextBox: () => void
  onSparks: (op: SparkOp) => string | null
  onFormat: (patch: Record<string, unknown>) => void
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
  onOpenChartTypeMenu: (x: number, y: number) => void
  onOpenFreezeMenu: (x: number, y: number) => void
  setPage: SetPage
  onBreaksMenu: (x: number, y: number) => void
  onGroupMenu: (x: number, y: number) => void
  onHeaders: () => void
  sortFilter: SortFilterActions
  pivots: PivotActions
  onMerge: () => void
  onOpenBordersMenu: (x: number, y: number) => void
  /** How the letters selected in the cell being typed in look. */
  letterLook: TextLook | null
  draftComment: DraftComment | null
  noteAsked: { id: string } | null
  comments: CommentActions
  linkAsked: number
  onAskLink: () => void
  onCancelLink: () => void
  links: { open: (link: { address: string }) => void; set: (typed: string | null) => void }
}) {
  const csv = useEngineSelector(engine, (e) => e.state.csv, false)
  const inPivot = useEngineSelector(engine, (e) => !!e.pivotAt(), false)
  const sparked = useEngineSelector(engine, (e) => !!e.cell?.spark, false)
  const tabled = useEngineSelector(engine, (e) => !!e.cell?.table, false)
  const commented = useEngineSelector(engine, (e) => e.commentsOf(e.state.sheet).length > 0, false)
  const link = useEngineSelector(engine, (e) => ({ is: !!e.cell?.link, at: `${e.state.sheet}:${e.state.focus.join()}` }), { is: false, at: '' })
  // The cell a link was asked for on, until another is picked: its field shows, and only then takes the keyboard.
  const asked = useRef({ times: 0, at: '' })
  if (asked.current.times !== linkAsked) asked.current = { times: linkAsked, at: linkAsked ? link.at : '' }
  else if (asked.current.at !== link.at) asked.current.at = ''
  const asking = asked.current.at ? linkAsked : 0
  const linking = link.is || !!asking
  const inserts = (icons: boolean) => (
    <InsertBlock icons={icons}>
      <ActGrid icons={icons}>
        <Act
          icon={<ChartColumn size={15} />}
          label="Chart"
          aria-label="Insert chart"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onOpenChartTypeMenu(r.left, r.bottom + 4)
          }}
        />
        <Act icon={<ImageIcon size={15} />} label="Picture" aria-label="Insert picture…" onClick={onPickPictures} />
        <Act
          icon={<ShapesIcon size={15} />}
          label="Shape"
          aria-label="Insert shape"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onOpenShapeMenu(r.left, r.bottom + 4)
          }}
        />
        <Act icon={<Type size={15} />} label="Text box" aria-label="Insert text box" onClick={onTextBox} />
        <Act icon={<Link size={15} />} label="Link" active={link.is} title={withKeys('Add or edit link', 'xlsx.link')} onClick={onAskLink} />
        <Act icon={<MessageSquarePlus size={15} />} label="Comment" aria-label="Insert comment" title={withKeys('Add comment', 'xlsx.comment')} onClick={() => comments.add(false)} />
      </ActGrid>
      {chartNote && <p className="ed-empty">{chartNote}</p>}
    </InsertBlock>
  )
  const moment = useEngineSelector(engine, momentOf, AT_START)
  const smart = useSettings((s) => s.labs.smartSidebar)
  // Their blocks need the room.
  const compact = inPivot || sparked || tabled || linking
  return (
    <TabbedBlocks
      kind="xlsx"
      names={tabled ? { 'sort-filter': 'Table' } : undefined}
      asked={[draftComment, noteAsked, linkAsked]}
      moment={moment}
      wanted={[...(draftComment || noteAsked ? ['comments'] : []), ...(asking ? ['link'] : [])]}
      edit={
        object && (
          <>
            {object}
            {inserts(true)}
          </>
        )
      }
      aside={[...(inPivot ? ['rows-columns'] : []), ...(commented || draftComment ? [] : ['comments'])]}
      blocks={{
        pivot: inPivot && <PivotPanel engine={engine} actions={pivots} />,
        sparklines: sparked && <SparkPanel engine={engine} onChange={onSparks} />,
        cells: (
          <CellNumberFormatSection engine={engine} onFormat={onFormat}>
            <CellTextSection engine={engine} letters={letterLook} onFormat={onFormat} onOpenBordersMenu={onOpenBordersMenu} />
            <CellAlignFields engine={engine} onFormat={onFormat} onMerge={onMerge} />
          </CellNumberFormatSection>
        ),
        comments: !csv && <CommentsSectionShell engine={engine} draft={draftComment} editing={noteAsked} actions={comments} />,
        link: !csv && linking && <LinkSection engine={engine} asked={asking} onCancel={onCancelLink} onOpen={links.open} onSet={links.set} />,
        'sort-filter': <DataSection engine={engine} actions={sortFilter} onRun={onRun} onPivot={() => pivots.open({ kind: 'create' })} onSlicers={pivots.slicers} />,
        chart: !csv && inserts(compact),
        'table-more': !csv && tabled && <LazyTableOptions engine={engine} onRun={onRun} />,
        'alt-table': !csv && tabled && <LazyTableAltText engine={engine} onRun={onRun} />,
        conditional: !csv && <ConditionalSectionShell engine={engine} onRun={onRun} />,
        validation: !csv && <ValidationSectionShell engine={engine} onRun={onRun} />,
        'rows-columns': <RowsColumnsSection engine={engine} onRun={onRun} onOpenFreezeMenu={onOpenFreezeMenu} onGroupMenu={onGroupMenu} />,
        'page-setup': !csv && <PageSetupSectionShell engine={engine} setPage={setPage} onBreaksMenu={onBreaksMenu} onHeaders={onHeaders} part={smart ? 'page' : undefined} />,
        'print-more': !csv && smart && <PageSetupSectionShell engine={engine} setPage={setPage} onBreaksMenu={onBreaksMenu} onHeaders={onHeaders} part="more" />,
        sheet: !csv && (
          <SheetMetaSection engine={engine} onRun={onRun}>
            <SheetSizeFields engine={engine} onRun={onRun} />
          </SheetMetaSection>
        ),
        encoding: csv && <EncodingSection engine={engine} onRun={onRun} />,
        check: <CheckSection doc={{ kind: 'xlsx', engine }} />,
        file: (
          <Section title="File">
            <p className="ed-empty">{path ? path.replace(/^\/Users\/[^/]+/, '~') : 'Not saved yet'}</p>
          </Section>
        ),
      }}
    />
  )
})

const CellTextSection = memo(function CellTextSection({
  engine,
  letters,
  onFormat,
  onOpenBordersMenu,
}: {
  engine: SheetsEngine
  letters: TextLook | null
  onFormat: (patch: Record<string, unknown>) => void
  onOpenBordersMenu: (x: number, y: number) => void
}) {
  const cell = useEngineSelector(
    engine,
    (e) => ({
      font: e.cell?.font ?? 'Calibri',
      size: e.cell?.size ?? 11,
      bold: !!e.cell?.bold,
      italic: !!e.cell?.italic,
      underline: !!e.cell?.underline,
      strike: !!e.cell?.strike,
      color: e.cell?.color ?? null,
      fill: e.cell ? JSON.stringify(cellFill(e.cell)) : 'null',
      csv: e.state.csv,
    }),
    { font: 'Calibri', size: 11, bold: false, italic: false, underline: false, strike: false, color: null as string | null, fill: 'null', csv: false },
  )
  const t = letters ? { ...cell, font: letters.font ?? cell.font, size: letters.size ?? cell.size, bold: !!letters.bold, italic: !!letters.italic, underline: !!letters.underline, strike: !!letters.strike, color: letters.color ?? null } : cell
  const fill = useMemo(() => JSON.parse(t.fill) as FillLook | null, [t.fill])
  const fontOptions = useMemo(
    () => [...new Set([...(t.font ? [t.font] : []), ...FONTS])].map((f) => ({ value: f, label: f })),
    [t.font],
  )
  return (
    <>
      <div className="ed-font-row">
        <SelectField value={t.font} options={fontOptions} onChange={(f) => onFormat({ font: f })} />
        <NumberField label={<span className="sr-label">Font size</span>} value={t.size} precision={1} step={1} min={1} max={409} onCommit={(v) => onFormat({ size: v })} />
      </div>
      <Tools>
        {!t.csv && <FormatPainter engine={engine} />}
        <IconButton label={`Bold (${keyLabel('Mod+B')})`} active={t.bold} onClick={() => onFormat({ bold: !t.bold })}>
          <Bold size={15} />
        </IconButton>
        <IconButton label={`Italic (${keyLabel('Mod+I')})`} active={t.italic} onClick={() => onFormat({ italic: !t.italic })}>
          <Italic size={15} />
        </IconButton>
        <IconButton label={`Underline (${keyLabel('Mod+U')})`} active={t.underline} onClick={() => onFormat({ underline: !t.underline })}>
          <Underline size={15} />
        </IconButton>
        <IconButton label="Strikethrough" active={t.strike} onClick={() => onFormat({ strike: !t.strike })}>
          <Strikethrough size={15} />
        </IconButton>
        {letters && (
          <>
            <IconButton label="Superscript" active={letters.vert === 'super'} onClick={() => onFormat({ vert: letters.vert === 'super' ? null : 'super' })}>
              <Superscript size={15} />
            </IconButton>
            <IconButton label="Subscript" active={letters.vert === 'sub'} onClick={() => onFormat({ vert: letters.vert === 'sub' ? null : 'sub' })}>
              <Subscript size={15} />
            </IconButton>
          </>
        )}
      </Tools>
      <ColorDots value={t.color} colors={TEXT_COLORS} label="Text color" theme={t.csv ? undefined : engine.theme} onChange={(color) => onFormat({ color })} />
      <CellFillFields look={fill} accent={engine.theme.find((c) => c[0] === 'accent1')?.[1] ?? '#4472C4'} theme={t.csv ? undefined : engine.theme} onChange={(look) => onFormat(fillPatch(look))}>
        <Act
          icon={<Grid2x2 size={15} />}
          label="Borders"
          aria-haspopup="menu"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            onOpenBordersMenu(r.left, r.bottom + 4)
          }}
        />
      </CellFillFields>
    </>
  )
})

const CellAlignFields = memo(function CellAlignFields({
  engine,
  onFormat,
  onMerge,
}: {
  engine: SheetsEngine
  onFormat: (patch: Record<string, unknown>) => void
  onMerge: () => void
}) {
  const { align, valign, wrap, shrink, merged, borderColor, borderStyle, csv } = useEngineSelector(
    engine,
    (e) => ({
      align: (e.cell?.align as 'left' | 'center' | 'right' | null) ?? null,
      valign: (e.cell?.valign as 'top' | 'center' | 'bottom' | null) ?? 'bottom',
      wrap: !!e.cell?.wrap,
      shrink: !!e.cell?.shrink,
      merged: !!e.cell?.merged,
      borderColor: e.cell?.borderColor ?? null,
      borderStyle: e.cell?.borderStyle ?? null,
      csv: e.state.csv,
    }),
    { align: null as 'left' | 'center' | 'right' | null, valign: 'bottom' as 'top' | 'center' | 'bottom', wrap: false, shrink: false, merged: false, borderColor: null as string | null, borderStyle: null as string | null, csv: false },
  )
  return (
    <>
      <Tools>
        {(
          [
            ['left', 'Align left', <AlignLeft size={15} key="l" />],
            ['center', 'Center', <AlignCenter size={15} key="c" />],
            ['right', 'Align right', <AlignRight size={15} key="r" />],
          ] as const
        ).map(([value, label, icon]) => (
          <IconButton key={value} label={label} active={align === value} onClick={() => onFormat({ align: value })}>
            {icon}
          </IconButton>
        ))}
        {(
          [
            ['top', 'Top', <AlignVerticalJustifyStart size={15} key="t" />],
            ['center', 'Middle', <AlignVerticalJustifyCenter size={15} key="m" />],
            ['bottom', 'Bottom', <AlignVerticalJustifyEnd size={15} key="b" />],
          ] as const
        ).map(([value, label, icon]) => (
          <IconButton key={value} label={label} active={valign === value} onClick={() => onFormat({ valign: value })}>
            {icon}
          </IconButton>
        ))}
        <IconButton label={merged ? 'Unmerge' : 'Merge'} title={merged ? 'Unmerge cells' : 'Merge cells'} active={merged} onClick={onMerge}>
          <Merge size={15} />
        </IconButton>
        <IconButton label="Wrap" title="Wrap text" active={wrap} onClick={() => onFormat({ wrap: !wrap })}>
          <WrapText size={15} />
        </IconButton>
        <IconButton label="Shrink" title="Shrink text to fit its cell" active={shrink} onClick={() => onFormat({ shrink: !shrink })}>
          <Shrink size={15} />
        </IconButton>
      </Tools>
      {borderColor && (
        <div className="ed-pair">
          <SelectField value={BORDER_LINES.some((l) => l.value === borderStyle) ? borderStyle : null} placeholder="Other" options={BORDER_LINES} onChange={(style) => onFormat({ borderStyle: style })} />
          <ColorField value={borderColor} label="Border color" theme={csv ? undefined : engine.theme} onChange={(hex) => onFormat({ borderColor: hex })} />
        </div>
      )}
    </>
  )
})

const RowsColumnsSection = memo(function RowsColumnsSection({
  engine,
  onRun,
  onOpenFreezeMenu,
  onGroupMenu,
}: {
  engine: SheetsEngine
  onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown
  onOpenFreezeMenu: (x: number, y: number) => void
  onGroupMenu: (x: number, y: number) => void
}) {
  const { frozen, csv } = useEngineSelector(engine, (e) => ({ frozen: e.geometryOf(e.state.sheet).info.frozen.some(Boolean), csv: e.state.csv }), { frozen: false, csv: false })
  return (
    <Section title="Rows and columns">
      <ActGrid fit>
        <Act icon={<ArrowUpToLine size={15} />} label="Row above" title="Insert row above" onClick={() => onRun({ cmd: 'shiftRows', sheet: engine.state.sheet, at: engine.range.r0, n: 1 })} />
        <Act icon={<ArrowDownToLine size={15} />} label="Row below" title="Insert row below" onClick={() => onRun({ cmd: 'shiftRows', sheet: engine.state.sheet, at: engine.range.r1 + 1, n: 1 })} />
        <Act icon={<ArrowLeftToLine size={15} />} label="Column left" title="Insert column left" onClick={() => onRun({ cmd: 'shiftCols', sheet: engine.state.sheet, at: engine.range.c0, n: 1 })} />
        <Act icon={<ArrowRightToLine size={15} />} label="Column right" title="Insert column right" onClick={() => onRun({ cmd: 'shiftCols', sheet: engine.state.sheet, at: engine.range.c1 + 1, n: 1 })} />
        <DeleteLinesActs engine={engine} onRun={onRun} />
        {!csv && <HideLinesActs engine={engine} onRun={onRun} />}
        {!csv && (
          <>
            <Act
              icon={<ListTree size={15} />}
              label="Group"
              title="Group rows or columns"
              aria-haspopup="menu"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                onGroupMenu(r.left, r.bottom + 4)
              }}
            />
            <Act
              icon={<Snowflake size={15} />}
              label="Freeze panes"
              active={frozen}
              title="Keep rows or columns visible while scrolling"
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                onOpenFreezeMenu(r.left, r.bottom + 4)
              }}
            />
          </>
        )}
      </ActGrid>
      {csv && <SheetSizeFields engine={engine} onRun={onRun} />}
    </Section>
  )
})

/** How many rows and columns the sheet has. */
function SheetSizeFields({ engine, onRun }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown }) {
  const { rows, cols } = useEngineSelector(
    engine,
    (e) => {
      const { rows, cols } = e.geometryOf(e.state.sheet).info
      return { rows, cols }
    },
    { rows: 0, cols: 0 },
  )
  return (
    <div className="grid-2">
      <NumberField label="Rows" value={rows} min={1} max={1048576} onCommit={(nextRows) => onRun({ cmd: 'sheetSize', sheet: engine.state.sheet, rows: nextRows, cols: engine.geometryOf(engine.state.sheet).info.cols })} />
      <NumberField label="Columns" value={cols} min={1} max={16384} onCommit={(nextCols) => onRun({ cmd: 'sheetSize', sheet: engine.state.sheet, rows: engine.geometryOf(engine.state.sheet).info.rows, cols: nextCols })} />
    </div>
  )
}

/** Plain cell fill (none/color) rendered inline; gradient/pattern lazy-loads `LookFields.tsx`. */
function CellFillFields({ look, accent, theme, onChange, children }: { look: FillLook | null; accent: string; theme?: ThemeColors; onChange: (look: FillLook) => void; /** Goes beside it. */ children: React.ReactNode }) {
  if (look?.kind === 'gradient' || look?.kind === 'pattern') {
    return (
      <>
        {children}
        <LazyFillFields cell label="Fill" look={look} kinds={['none', 'color', 'gradient', 'pattern']} accent={accent} theme={theme} onChange={onChange} />
      </>
    )
  }
  const change = (to: string) => {
    const main = look?.kind === 'color' ? look.hex : accent
    const plain = '#FFFFFF'
    if (to === 'none') onChange({ kind: 'none' })
    else if (to === 'color') onChange({ kind: 'color', hex: main })
    else if (to === 'gradient') onChange({ kind: 'gradient', stops: [[0, main], [100, main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : accent]], angle: 90, from: 'center', turns: true })
    else if (to === 'pattern') onChange({ kind: 'pattern', preset: 'lightUp', fore: accent, back: main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : main })
  }
  return (
    <>
      <div className="ed-pair">
        <SelectField label="Fill" value={look?.kind ?? null} placeholder="Mixed" options={CELL_FILL_KINDS} onChange={change} />
        {children}
      </div>
      {look?.kind === 'color' && <ColorField value={look.hex} label="Fill color" theme={theme} onChange={(to) => onChange({ kind: 'color', hex: `#${to}` })} />}
      {!look && <ColorField value={null} label="Fill color" theme={theme} onChange={(hex) => onChange({ kind: 'color', hex: `#${hex}` })} />}
    </>
  )
}

const DataSection = memo(function DataSection({ engine, actions, onRun, onPivot, onSlicers }: { engine: SheetsEngine; actions: SortFilterActions; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown; onPivot: () => void; onSlicers: () => void }) {
  const table = useEngineSelector(engine, (e) => e.cell?.table?.range ?? '', '')
  const { on, active, at, csv } = useEngineSelector(
    engine,
    (e) => {
      const [r, c] = e.state.anchor
      const filters = e.geometryOf(e.state.sheet).info.filters
      const f = filters?.find((f) => r >= f.row && r <= f.r1 && c >= f.c0 && c <= f.c1) ?? filters?.[0]
      return { on: !!f, active: !!f?.active.length, at: f ? `${f.row},${f.c0}` : '', csv: e.state.csv }
    },
    { on: false, active: false, at: '', csv: false },
  )
  const [row, col] = at.split(',').map(Number)
  const quick = (desc: boolean) => actions.sort([{ col: engine.state.anchor[1], desc }])
  const preload = () => {
    if (!engine.commandsHere) void engine.loadCommands().catch(() => {})
  }
  return (
    <Section title={table ? 'Table' : 'Data'} actions={table && <span className="block-count">{table}</span>}>
      {table && <LazyTableStyle engine={engine} />}
      <div onPointerEnter={preload} onFocus={preload}>
      <ActGrid fit>
        <Act icon={<ArrowDownAZ size={15} />} label="Sort A to Z" title="Sort rows by this column, lowest first" onClick={() => quick(false)} />
        <Act icon={<ArrowDownZA size={15} />} label="Sort Z to A" title="Sort rows by this column, highest first" onClick={() => quick(true)} />
        <Act icon={<ArrowUpDown size={15} />} label="Sort by…" title="Sort by more than one column" onClick={actions.openSort} />
        {!csv && (
          <Act
            icon={<Funnel size={15} />}
            label="Filter"
            active={on}
            title={on ? 'Remove filters and show all rows' : 'Add filter buttons to the first row'}
            onClick={actions.toggleFilter}
          />
        )}
        {active && <Act icon={<FunnelX size={15} />} label="Show all" title="Clear every column’s filter" onClick={() => actions.clearFilter(row, col)} />}
        {active && <Act icon={<RotateCw size={15} />} label="Reapply" title="Filter again after changing cells" onClick={() => actions.reapplyFilter(row, col)} />}
        {!csv && <MakeTableActs engine={engine} onRun={onRun} onPivot={onPivot} onSlicers={onSlicers} />}
      </ActGrid>
      </div>
    </Section>
  )
})

/** Makes a table or PivotTable of the picked cells, or slicers for the table they're in. */
const MakeTableActs = memo(function MakeTableActs({ engine, onRun, onPivot, onSlicers }: { engine: SheetsEngine; onRun: (cmd: Record<string, unknown> & { cmd: string }) => unknown; onPivot: () => void; onSlicers: () => void }) {
  const tabled = useEngineSelector(engine, (e) => !!e.cell?.table, false)
  const failed = (message: string) => void showDialog({ kind: 'info', title: 'Can’t make a table', message, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
  const make = () => {
    const { sheet } = engine.state
    const range = engine.range
    const editRevision = engine.editRevision
    engine.afterCommands(
      () => {
        if (engine.editRevision !== editRevision) return
        const out = onRun({ cmd: 'createTable', sheet, range }) as { error?: string } | null
        if (out?.error) failed(out.error)
      },
      () => failed('Check your internet connection and try again.'),
    )
  }
  return (
    <>
      {tabled ? (
        <Act icon={<Funnel size={15} />} label="Slicers…" aria-label="Insert slicers…" title="Filter the table with buttons" onClick={onSlicers} />
      ) : (
        <Act icon={<Table2 size={15} />} label="Make table" title="Use the first row as headers" onClick={make} />
      )}
      <Act icon={<Sheet size={15} />} label="PivotTable…" title="Summarize data by category" onClick={onPivot} />
    </>
  )
})
