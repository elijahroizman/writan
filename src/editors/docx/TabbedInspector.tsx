// Word’s inspector with the tabs that Labs turns on. The one without them is in DocxEditor.tsx.

import { AlignCenter, AlignJustify, AlignLeft, AlignRight, ArrowDownToLine, ArrowLeftToLine, ArrowRightToLine, ArrowUpToLine, Bold, CaseUpper, ChevronDown, Columns3, Droplet, FileSpreadsheet, FoldHorizontal, FoldVertical, Grid2x2, Highlighter, Image as ImageIcon, IndentDecrease, IndentIncrease, Italic, List, ListOrdered, MessageSquarePlus, Minus, PanelBottom, PanelTop, PilcrowLeft, PilcrowRight, RemoveFormatting, SeparatorHorizontal, Sigma, Square, SquareDashed, StretchHorizontal, Strikethrough, Subscript, Superscript, Table, TableCellsMerge, TableCellsSplit, Trash2, Underline } from 'lucide-react'
import { lazy, type ReactNode, Suspense, useMemo, useState } from 'react'
import type { EditorProps } from '../../App'
import { CheckSection } from '../../check/CheckSection'
import { Button, Checkbox, IconButton, NumberField, Section, Segmented, SelectField, Switch, TableSizePicker, ThemeColorsButton } from '../../components/ui'
import type { CommentEditor } from '../../engine/word/comments'
import type { ParaIndents, TablePart, TableState, TableStyleInfo, WordEngine } from '../../engine/word/engine'
import { ImageInsertTrigger, type PageSetup, useDocxEditor, useEditorCommand, useEditorState, useEditorValueCommand, useFontFamily, useHeaderFooterState, usePageSetup, useParagraphStyle, useParaIndents, useThemeColors, useWordSelector } from '../../engine/word/react'
import { keyLabel } from '../../lib/keys'
import { LinkedExcelSection } from '../../links/LinkedExcelSection'
import type { ExcelLink, ExcelLinksController } from '../../links/excelLinks'
import { personName } from '../../state/name'
import { withKeys } from '../../state/shortcuts'
import { AltTextSection } from '../AltText'
import { Act, ActGrid, BlockRow, ColorDots, Count, FormatPainter, InsertBlock, TabbedBlocks, TEXT_COLORS, Tools } from '../blocks'
import { SECTION_STARTS as STARTS } from './BreakMenu'
import { CommentsSection, CommentStore, useComments } from './Comments'
import { CELL_FILLS, CommandButton, HIGHLIGHTS, ImageSection, LinkButton, NewControl, ReferenceActions, useHasSelectedText } from './DocxEditor'
import { ListMenu } from './ListMenu'
import { NewShapes } from './NewShapes'
import { BreakMenu, Columns, HeaderFooterSection, PAPER } from './PageLayout'
import { ParagraphFormat } from './ParagraphFormat'
import type { Moment } from '../smart/choose'
import type { ReferenceDialog } from './References'
import { Restriction } from './Restriction'
import { sortStyles, StyleMenu } from './StyleMenu'
import { TrackedChanges } from './TrackedChanges'
import { HALF_INCH, LetterSpacing, TWIPS_PER_INCH, TWIPS_PER_POINT } from './fields'
import { changeLayout, useCommands } from './useCommands'

const ControlSections = lazy(() => import('./Controls'))
const MathInspectorSection = lazy(() => import('../../math/MathInspectorSection').then((m) => ({ default: m.MathInspectorSection })))
const ShapeSections = lazy(() => import('./TabbedShapes').then((m) => ({ default: m.ShapeSections })))
const TableStyleGallery = lazy(() => import('./TableStyleGallery').then((m) => ({ default: m.TableStyleGallery })))

/** A `CommandButton` with its name. */
function CommandAct({ slot, ...act }: { slot: Parameters<typeof useEditorCommand>[0]; label: string; title?: string; icon: ReactNode }) {
  const cmd = useEditorCommand(slot)
  return <Act {...act} active={cmd.isActive} disabled={!cmd.isEnabled} onMouseDown={(e) => e.preventDefault()} onClick={() => cmd.execute()} />
}

const AT_START: Moment = { sel: 'caret', in: 'body', para: 'body' }
/** What's selected and where, for the smart sidebar. */
function momentOf({ state: s }: WordEngine): Moment {
  const style = (s.style ?? '').toLowerCase()
  return {
    sel: s.image ? 'image' : s.drawing ? 'shape' : s.mathTag ? 'equation' : s.table?.cells ? 'cells' : s.hasSelection ? 'text' : 'caret',
    in: s.textBox ? 'textbox' : (s.headerFooter ?? (s.note !== null ? 'footnote' : s.table ? 'table' : 'body')),
    para: /^toc/.test(style) ? 'toc' : /title/.test(style) ? 'title' : /heading/.test(style) ? 'heading' : /caption/.test(style) ? 'caption' : /quote/.test(style) ? 'quote' : s.list ? 'list' : 'body',
  }
}

export function Inspector({
  tab,
  comments,
  host,
  onHeaderFooter,
  onCrop,
  onEditImage,
  excelLinks,
  onOpenExcelModal,
  onOpenExcelSource,
  onOpenMathModal,
  onWatermark,
  onReference,
  onEditMathModal,
}: {
  tab: EditorProps['tab']
  comments: CommentStore
  host: CommentEditor | null
  onHeaderFooter: (position: 'header' | 'footer') => void
  onCrop: () => void
  onEditImage: () => void
  excelLinks: ExcelLinksController
  onOpenExcelModal: () => void
  onOpenExcelSource: (link: ExcelLink) => void
  onOpenMathModal: () => void
  onWatermark: () => void
  onReference: (kind: ReferenceDialog) => void
  onEditMathModal: () => void
}) {
  const style = useParagraphStyle()
  const family = useFontFamily()
  const size = useEditorValueCommand('font.size')
  const color = useEditorValueCommand('text.color')
  const theme = useThemeColors()
  const highlight = useEditorValueCommand('text.highlight')
  const spacing = useEditorValueCommand('list.lineSpacing')
  const alignLeft = useEditorCommand('alignment.left')
  const alignCenter = useEditorCommand('alignment.center')
  const alignRight = useEditorCommand('alignment.right')
  const alignJustify = useEditorCommand('alignment.justify')
  const pageBreak = useEditorCommand('insert.pageBreak')
  const editor = useDocxEditor()
  const backToDocument = () => editor?.focus()
  const [tableOpen, setTableOpen] = useState(false)
  const [highlightOpen, setHighlightOpen] = useState(false)
  const hasSelection = useHasSelectedText()
  const headerFooter = useHeaderFooterState()
  const canComment = useWordSelector((e) => !['readOnly', 'forms'].includes(e.state.restriction?.kind ?? ''), true)
  const inControl = useWordSelector((e) => !!e.state.control, false)
  const drawn = useWordSelector((e) => !!(e.state.image || e.state.drawing || e.state.textBox), false)
  const mathTag = useEditorState((s) => s.mathTag)
  const indents = useParaIndents()
  const letters = useEditorValueCommand('text.spacing')
  const alt = useEditorState((s) => s.alt)
  const decorates = useEditorState((s) => s.decorates)
  const ofTable = useEditorState((s) => !s.image && !s.drawing)
  const pictured = useEditorState((s) => !!s.image)
  const altText = alt && <AltTextSection alt={alt} decorates={decorates} onChange={(alt) => editor?.run({ cmd: 'altText', alt })} />

  const alignment = alignCenter.isActive ? 'center' : alignRight.isActive ? 'right' : alignJustify.isActive ? 'justify' : alignLeft.isActive ? 'left' : null
  const alignCommands = { left: alignLeft, center: alignCenter, right: alignRight, justify: alignJustify }

  const styleOptions = useMemo(() => sortStyles(style.options).map((o) => ({ value: o.styleId, label: o.name })), [style.options])

  const inTable = useWordSelector((e) => !!e.state.table, false)
  const onObject = useWordSelector((e) => !!(e.state.image || e.state.drawing), false)
  const selected = onObject ? 'object' : headerFooter?.editing ? 'margin' : drawn ? 'box' : inTable ? 'table' : ''
  useComments(comments)
  const tracked = useWordSelector((e) => e.state.tracking || e.revisions().length > 0, false)
  const commented = !!comments.draft || comments.threads.length > 0 || tracked
  // One that floats isn't in a paragraph.
  const floats = useWordSelector((e) => e.state.drawing, false)
  const aside = [...(commented ? [] : ['comments']), ...(onObject ? ['text', 'text-more'] : []), ...(floats ? ['paragraph', 'spacing'] : [])]
  // Everything to insert, or only icons for the most used while something's selected, whose controls need the room.
  const all = !selected
  const inserts = (
    <InsertBlock icons={!all}>
      <ActGrid icons={!all}>
        <Act icon={<Table size={15} />} label="Table" active={tableOpen} onClick={() => setTableOpen(!tableOpen)} aria-expanded={tableOpen} />
        <ImageInsertTrigger className="act" title="Image">
          <ImageIcon size={15} />
          <span className="act-label">Image</span>
        </ImageInsertTrigger>
        <NewShapes editor={editor} />
        <LinkButton />
        <Act icon={<MessageSquarePlus size={15} />} label="Comment" aria-label="Insert comment" title={hasSelection ? withKeys('Add comment', 'docx.comment') : 'Select some text to comment on'} disabled={!hasSelection || !canComment || !host} onMouseDown={(e) => e.preventDefault()} onClick={() => host && comments.begin(host)} />
        <Act
          icon={<Sigma size={15} />}
          label="Equation"
          title={withKeys('Insert LaTeX math', 'docx.math')}
          disabled={!editor}
          onMouseDown={(e) => e.preventDefault()}
          onClick={onOpenMathModal}
        />
        <Act icon={<SeparatorHorizontal size={15} />} label="Page break" disabled={!pageBreak.isEnabled} onMouseDown={(e) => e.preventDefault()} onClick={() => pageBreak.execute()} />
        {all && (
          <>
            <BreakMenu disabled={!pageBreak.isEnabled} />
            <NewControl />
            <Act
              icon={<FileSpreadsheet size={15} />}
              label="From Excel"
              title="Link a live range or chart from an open Excel workbook"
              disabled={!editor}
              onMouseDown={(e) => e.preventDefault()}
              onClick={onOpenExcelModal}
            />
          </>
        )}
      </ActGrid>
      {tableOpen && (
        <TableSizePicker
          onPick={(rows, cols) => {
            setTableOpen(false)
            editor?.run({ cmd: 'insertTable', rows, cols })
            editor?.focus()
          }}
        />
      )}
    </InsertBlock>
  )

  const moment = useWordSelector(momentOf, AT_START)

  return (
    <TabbedBlocks
      kind="docx"
      asked={[comments.draft, headerFooter?.editing]}
      moment={moment}
      wanted={[...(comments.draft ? ['comments'] : []), ...(headerFooter?.editing ? ['header-footer'] : [])]}
      aside={aside}
      names={{ image: pictured ? 'Image' : 'Shape' }}
      blocks={{
        text: (
          <>
            {inControl && (
              <Suspense fallback={null}>
                <ControlSections />
              </Suspense>
            )}
            <Section title="Text">
              <div className="ed-style-row">
                <SelectField value={style.value} options={styleOptions} onChange={style.setValue} onPicked={backToDocument} disabled={!style.isEnabled} placeholder="Style" />
                <StyleMenu value={style.value} options={style.options} />
              </div>
              <div className="ed-font-row">
                <SelectField value={family.value} options={family.options.map((f) => ({ value: f, label: f }))} onChange={family.setValue} onPicked={backToDocument} disabled={!family.isEnabled} placeholder="Font" />
                <NumberField
                  label={<span className="sr-label">Font size</span>}
                  // The editor speaks half-points (Word's unit); show points.
                  value={size.value != null ? Number(size.value) / 2 : null}
                  precision={1}
                  step={1}
                  min={1}
                  max={400}
                  disabled={!size.isEnabled}
                  onCommit={(v) => size.execute(Math.round(v * 2))}
                  onEnter={backToDocument}
                />
              </div>
              <Tools>
                <FormatPainter engine={editor} />
                <CommandButton slot="text.bold" label={`Bold (${keyLabel('Mod+B')})`}>
                  <Bold size={15} />
                </CommandButton>
                <CommandButton slot="text.italic" label={`Italic (${keyLabel('Mod+I')})`}>
                  <Italic size={15} />
                </CommandButton>
                <CommandButton slot="text.underline" label={`Underline (${keyLabel('Mod+U')})`}>
                  <Underline size={15} />
                </CommandButton>
                <CommandButton slot="text.strike" label="Strikethrough">
                  <Strikethrough size={15} />
                </CommandButton>
                <CommandButton slot="script.super" label="Superscript">
                  <Superscript size={15} />
                </CommandButton>
                <CommandButton slot="script.sub" label="Subscript">
                  <Subscript size={15} />
                </CommandButton>
                <CommandButton slot="format.clear" label="Clear formatting">
                  <RemoveFormatting size={15} />
                </CommandButton>
              </Tools>
              <ColorDots value={color.value} colors={TEXT_COLORS} theme={theme} onChange={(hex) => color.execute(hex)} disabled={!color.isEnabled} label="Text color">
                <IconButton
                  label="Highlight"
                  size="sm"
                  active={highlightOpen || (!!highlight.value && highlight.value !== 'none')}
                  aria-expanded={highlightOpen}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => setHighlightOpen(!highlightOpen)}
                >
                  <Highlighter size={14} />
                </IconButton>
              </ColorDots>
              {highlightOpen && (
                <div className="color-dots highlight-dots" role="group" aria-label="Highlight">
                  {HIGHLIGHTS.map((h) => (
                    <button
                      key={h.value}
                      type="button"
                      aria-label={`${h.name} highlight`}
                      aria-pressed={highlight.value === h.value}
                      title={highlight.value === h.value ? `${h.name} highlight (click to remove)` : `${h.name} highlight`}
                      className={`color-dot ${highlight.value === h.value ? 'on' : ''}`}
                      style={{ background: h.color }}
                      disabled={!highlight.isEnabled}
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => highlight.execute(highlight.value === h.value ? 'none' : h.value)}
                    />
                  ))}
                </div>
              )}
            </Section>
          </>
        ),
        'text-more': (
          <Section title="Caps and letter spacing">
            <ActGrid>
              <CommandAct slot="text.smallCaps" label="Small caps" icon={<CaseUpper size={15} />} />
            </ActGrid>
            <LetterSpacing value={letters.value} onCommit={letters.execute} onEnter={backToDocument} disabled={!letters.isEnabled} />
          </Section>
        ),
        paragraph: (
          <Section title="Paragraph">
            <Tools label="Alignment">
              {(
                [
                  ['left', 'Align left', <AlignLeft size={15} key="l" />],
                  ['center', 'Center', <AlignCenter size={15} key="c" />],
                  ['right', 'Align right', <AlignRight size={15} key="r" />],
                  ['justify', 'Justify', <AlignJustify size={15} key="j" />],
                ] as const
              ).map(([value, label, icon]) => (
                <IconButton
                  key={value}
                  label={label}
                  active={alignment === value}
                  disabled={!alignCommands[value].isEnabled}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => alignCommands[value].execute()}
                >
                  {icon}
                </IconButton>
              ))}
            </Tools>
            <Tools>
              <CommandButton slot="list.bullet" label="Bulleted list">
                <List size={15} />
              </CommandButton>
              <CommandButton slot="list.numbered" label="Numbered list">
                <ListOrdered size={15} />
              </CommandButton>
              <ListMenu />
              <CommandButton slot="list.outdent" label="Decrease indent">
                <IndentDecrease size={15} />
              </CommandButton>
              <CommandButton slot="list.indent" label="Increase indent">
                <IndentIncrease size={15} />
              </CommandButton>
            </Tools>
            <SelectField
              label="Line spacing"
              value={spacing.value != null ? String(spacing.value) : null}
              options={(spacing.options.length ? spacing.options : [1, 1.15, 1.5, 2]).map((v) => ({ value: String(v), label: String(v) }))}
              onChange={(v) => spacing.execute(Number(v))}
              onPicked={backToDocument}
              disabled={!spacing.isEnabled}
              // Nothing set on the paragraph itself: it spaces lines as its style says.
              placeholder="From style"
            />
          </Section>
        ),
        spacing: (
          <Section title="Indents and spacing">
            <IndentFields value={editor ? indents.value : null} set={indents.set} onEnter={backToDocument} />
            <ParagraphFormat>
              <CommandButton slot="direction.ltr" label="Left-to-right paragraph">
                <PilcrowRight size={15} />
              </CommandButton>
              <CommandButton slot="direction.rtl" label="Right-to-left paragraph">
                <PilcrowLeft size={15} />
              </CommandButton>
            </ParagraphFormat>
          </Section>
        ),
        insert: inserts,
        references: (
          <Section title="References">
            <ReferenceActions canInsert={pageBreak.isEnabled} onReference={onReference} />
          </Section>
        ),
        'header-footer': headerFooter?.editing && <HeaderFooterSection position={headerFooter.editing} />,
        equation: mathTag && (
          <Suspense fallback={null}>
            <MathInspectorSection mathTag={mathTag} onEdit={onEditMathModal} />
          </Suspense>
        ),
        image: drawn && (
          <>
            <ImageSection onCrop={onCrop} onEdit={onEditImage} />
            <Suspense fallback={null}>
              <ShapeSections />
            </Suspense>
          </>
        ),
        effects: drawn && (
          <Suspense fallback={null}>
            <ShapeSections effects />
          </Suspense>
        ),
        table: inTable && <TableSection />,
        'table-more': inTable && (
          <TableOptions />
        ),
        'alt-text': pictured && altText,
        'alt-shape': !pictured && !ofTable && altText,
        'alt-table': ofTable && altText,
        comments: (
          <CommentsSection store={comments} editor={host} canAdd={hasSelection} canComment={canComment}>
            <TrackedChanges />
          </CommentsSection>
        ),
        'linked-excel': (excelLinks.links.length > 0 || !!editor?.state.linkTag) && (
          <Section title="Linked Excel" collapsible>
            <LinkedExcelSection
              controller={excelLinks}
              activeTag={editor?.state.linkTag}
              onOpenInsert={onOpenExcelModal}
              onOpenSource={onOpenExcelSource}
            />
          </Section>
        ),
        page: <PageSection onWatermark={onWatermark} onHeaderFooter={onHeaderFooter} />,
        restriction: editor && (
          <Section title="Review">
            <TrackSwitch editor={editor} />
            <Restriction />
          </Section>
        ),
        check: editor && <CheckSection doc={{ kind: 'docx', engine: editor }} />,
        file: (
          <Section title="File">
            <p className="ed-empty">{tab.path ? tab.path.replace(/^\/Users\/[^/]+/, '~') : 'Not saved yet'}</p>
          </Section>
        ),
      }}
    />
  )
}

/** Shown while the caret is in a table: its style, rows, columns, cells, shading and borders. */
function TableSection() {
  const editor = useDocxEditor()
  const table = useEditorState((s) => s.table)
  const theme = useThemeColors()
  const ready = useCommands('Writan couldn’t change the table')
  if (!editor || !table) return null
  const run = (op: string, color?: string | null) =>
    void ready(() => {
      editor.run({ cmd: 'table', op, color: color ?? null })
      editor.focus()
    })
  const line = (op: string, label: string, name: string, icon: ReactNode) => <Act icon={icon} label={label} title={name} aria-label={name} onMouseDown={(e) => e.preventDefault()} onClick={() => run(op)} />
  return (
    <Section title="Table" actions={<span className="block-count">{`${table.rows} × ${table.columns}`}</span>}>
      <TableStyles table={table} />
      <TableParts table={table} />
      <ActGrid fit>
        {line('insertRowAbove', 'Row above', 'Insert row above', <ArrowUpToLine size={15} />)}
        {line('insertRowBelow', 'Row below', 'Insert row below', <ArrowDownToLine size={15} />)}
        {line('insertColumnLeft', 'Column left', 'Insert column left', <ArrowLeftToLine size={15} />)}
        {line('insertColumnRight', 'Column right', 'Insert column right', <ArrowRightToLine size={15} />)}
        {line('deleteRow', 'Delete row', 'Delete row', <Minus size={15} />)}
        {line('deleteColumn', 'Delete column', 'Delete column', <Minus size={15} />)}
      </ActGrid>
      <Suspense fallback={null}>
        <TableCells table={table} />
      </Suspense>
      <div className="color-dots" role="group" aria-label="Cell shading">
        {CELL_FILLS.map((c) => (
          <button
            key={c}
            type="button"
            aria-label={`Shade #${c}`}
            className="color-dot"
            style={{ background: `#${c}` }}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => run('fill', c === 'FFFFFF' ? null : c)}
          />
        ))}
        <ThemeColorsButton theme={theme} value={null} onPick={(color) => run('fill', color)} />
      </div>
      <ActGrid columns={3}>
        <Act icon={<Grid2x2 size={15} />} label="All" title="All borders" onMouseDown={(e) => e.preventDefault()} onClick={() => run('bordersAll')} />
        <Act icon={<Square size={15} />} label="Outside" title="Outside borders" onMouseDown={(e) => e.preventDefault()} onClick={() => run('bordersOutside')} />
        <Act icon={<SquareDashed size={15} />} label="None" title="No borders" onMouseDown={(e) => e.preventDefault()} onClick={() => run('bordersNone')} />
      </ActGrid>
      <ActGrid columns={1}>
        <Act icon={<Trash2 size={15} />} label="Delete table" onMouseDown={(e) => e.preventDefault()} onClick={() => run('delete')} />
      </ActGrid>
    </Section>
  )
}

/** The rest of the table's settings: which of its parts look different, its columns' width and its header row. */
function TableOptions() {
  const table = useEditorState((s) => s.table)
  if (!table) return null
  return (
    <Section title="Table options">
      <TableParts table={table} more />
      <Suspense fallback={null}>
        <TableWidths table={table} />
      </Suspense>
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
function PageSection({ onWatermark, onHeaderFooter }: { onWatermark: () => void; onHeaderFooter: (position: 'header' | 'footer') => void }) {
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

/** Indents in inches and spacing in points, as in Word's Paragraph dialog. */
function IndentFields({ value, set, onEnter: back }: { value: ParaIndents | null; set: (set: Partial<ParaIndents>) => void; onEnter?: () => void }) {
  const enabled = !!value
  const first = value?.firstLine ?? null
  const kind = first === null ? null : first > 0 ? 'first' : first < 0 ? 'hanging' : 'none'
  const side = (label: string, key: 'left' | 'right') => {
    const at = value?.[key] ?? null
    return (
      <NumberField
        label={label}
        suffix="in"
        value={at === null ? null : at / TWIPS_PER_INCH}
        precision={2}
        step={0.25}
        min={-22}
        max={22}
        disabled={!enabled}
        onCommit={(v) => set({ [key]: Math.round(v * TWIPS_PER_INCH) })}
        onEnter={back}
      />
    )
  }
  const space = (label: string, key: 'before' | 'after') => {
    const at = value?.[key] ?? null
    return (
      <NumberField
        label={label}
        suffix="pt"
        value={at === null ? null : at / TWIPS_PER_POINT}
        precision={1}
        step={2}
        min={0}
        max={1584}
        disabled={!enabled}
        onCommit={(v) => set({ [key]: Math.round(v * TWIPS_PER_POINT) })}
        onEnter={back}
      />
    )
  }
  return (
    <>
      <div className="grid-2">
        {side('Left', 'left')}
        {side('Right', 'right')}
      </div>
      <div className={first ? 'ed-font-row' : undefined}>
        <SelectField
          label="Special"
          value={kind}
          placeholder="Mixed"
          disabled={!enabled}
          options={[
            { value: 'none', label: 'None' },
            { value: 'first', label: 'First line' },
            { value: 'hanging', label: 'Hanging' },
          ]}
          onChange={(k) => {
            const by = Math.abs(first ?? 0) || HALF_INCH
            if (k) set({ firstLine: k === 'none' ? 0 : k === 'first' ? by : -by })
          }}
          onPicked={back}
        />
        {!!first && (
          <NumberField
            label={<span className="sr-label">Special indent by</span>}
            value={first ? Math.abs(first) / TWIPS_PER_INCH : null}
            precision={2}
            step={0.25}
            min={0}
            max={22}
            disabled={!enabled}
            onCommit={(v) => set({ firstLine: Math.round(v * TWIPS_PER_INCH) * (kind === 'hanging' ? -1 : 1) })}
            onEnter={back}
          />
        )}
      </div>
      <div className="grid-2">
        {space('Before', 'before')}
        {space('After', 'after')}
      </div>
    </>
  )
}

function useSetCells() {
  const editor = useDocxEditor()
  const ready = useCommands('Writan couldn’t change the table')
  return (set: object) =>
    void ready(() => {
      editor?.run({ cmd: 'tableCells', set })
      editor?.focus()
    })
}

function TableCells({ table }: { table: TableState }) {
  const [splitting, setSplitting] = useState(false)
  const set = useSetCells()
  const button = (label: string, icon: ReactNode, change: object, disabled = false) => (
    <IconButton label={label} disabled={disabled} onMouseDown={(e) => e.preventDefault()} onClick={() => set(change)}>
      {icon}
    </IconButton>
  )
  return (
    <>
      <Tools label="Cells">
        {button('Merge cells', <TableCellsMerge size={15} />, { merge: true }, !table.cells)}
        <IconButton label="Split cell" active={splitting} aria-expanded={splitting} onMouseDown={(e) => e.preventDefault()} onClick={() => setSplitting(!splitting)}>
          <TableCellsSplit size={15} />
        </IconButton>
        {button('Make columns the same width', <Columns3 size={15} />, { even: true })}
        {button('Fit columns to their text', <FoldHorizontal size={15} />, { contents: true })}
        {button('Fit table to the page', <StretchHorizontal size={15} />, { fit: true })}
      </Tools>
      {splitting && (
        <TableSizePicker
          onPick={(rows, cols) => {
            setSplitting(false)
            set({ split: [rows, cols] })
          }}
        />
      )}
    </>
  )
}

function TableWidths({ table }: { table: TableState }) {
  const editor = useDocxEditor()
  const set = useSetCells()
  return (
    <>
      <span className="field-caption">Column width, inches</span>
      <NumberField
        label={<span className="sr-label">Column width in inches</span>}
        value={table.columnWidth === null ? null : table.columnWidth / TWIPS_PER_INCH}
        precision={2}
        step={0.1}
        min={0.25}
        max={22}
        onCommit={(v) => set({ width: Math.round(v * TWIPS_PER_INCH) })}
        onEnter={() => editor?.focus()}
      />
      <Checkbox label="Repeat header row on each page" checked={table.headerRows} onChange={(headerRows) => set({ headerRows })} />
    </>
  )
}

const FLAGS: [TablePart, string][] = [
  ['firstRow', 'Header row'],
  ['lastRow', 'Total row'],
]

const MORE_FLAGS: typeof FLAGS = [
  ['firstColumn', 'First column'],
  ['lastColumn', 'Last column'],
  ['bandedRows', 'Row bands'],
  ['bandedColumns', 'Column bands'],
]

function TableStyles({ table }: { table: TableState }) {
  const editor = useDocxEditor()
  const [styles, setStyles] = useState<TableStyleInfo[] | null>(null)
  const read = () => setStyles(JSON.parse(editor?.doc.tableStyles() ?? '[]') as TableStyleInfo[])
  const ready = useCommands('Writan couldn’t load the table styles')
  const run = (cmd: { cmd: string; [key: string]: unknown }) =>
    void ready(() => {
      editor?.run(cmd)
      if (styles) read()
      editor?.focus()
    })
  return (
    <>
      <Button block className="ed-table-style" aria-expanded={!!styles} aria-label={`Table style: ${table.styleName ?? 'none'}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (styles ? setStyles(null) : void ready(read))}>
        <span className="btn-label">{table.styleName ?? 'No style'}</span>
        <ChevronDown size={14} />
      </Button>
      {styles && (
        <Suspense fallback={null}>
          <TableStyleGallery styles={styles} table={table} onPick={(style) => run({ cmd: 'tableLook', style })} />
        </Suspense>
      )}
    </>
  )
}

/** Which parts of the table the style gives their own look: its first and last row, or `more`. */
function TableParts({ table, more }: { table: TableState; more?: boolean }) {
  const editor = useDocxEditor()
  const ready = useCommands('Writan couldn’t change the table')
  const set = (part: TablePart, on: boolean) =>
    void ready(() => {
      editor?.run({ cmd: 'tableLook', part, on })
      editor?.focus()
    })
  return (
    <div className="grid-2">
      {(more ? MORE_FLAGS : FLAGS).map(([part, label]) => (
        <Checkbox key={part} label={label} checked={table.look[part]} onChange={(on) => set(part, on)} />
      ))}
    </div>
  )
}

function TrackSwitch({ editor, count }: { editor: WordEngine; count?: number }) {
  const tracking = useWordSelector((e) => e.state.tracking, false)
  const restricted = useWordSelector((e) => !!e.state.restriction, false)
  return (
    <BlockRow end={<Switch label="Track changes" checked={tracking} disabled={restricted} onChange={(on) => editor.setTracking(on, personName())} />}>
      Track changes <Count n={count} />
    </BlockRow>
  )
}
