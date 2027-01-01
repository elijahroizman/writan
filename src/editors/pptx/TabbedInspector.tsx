// PowerPoint’s inspector with the tabs that Labs turns on. The one without them is in Inspector.tsx.

import { ChartColumn, ChevronDown, Copy, Crop, EyeOff, FileSpreadsheet, FileVideo, FlipHorizontal2, FlipVertical2, Group, Highlighter, Image as ImageIcon, IndentDecrease, IndentIncrease, LayoutTemplate, List, ListOrdered, MessageSquarePlus, Palette, Pencil, Plus, Shapes, Sigma, SquareDashed, Subscript, Superscript, Table, Trash2, Type, Ungroup, Video } from 'lucide-react'
import { type ComponentProps, lazy, memo, Suspense, useEffect, useMemo, useState } from 'react'
import { CheckSection } from '../../check/CheckSection'
import { useCollab } from '../../collab/state'
import { Button, IconButton, type MenuEntry, NumberField, PopoverMenu, Section, Segmented, SelectField, Switch, TableSizePicker } from '../../components/ui'
import { DATE_FIELDS, dateField } from '../../engine/dates'
import { useEngineSelector } from '../../engine/selector'
import { type DesignInfo, DESIGNS, type Footers, type SelectedText, type SlidesEngine } from '../../engine/slides/engine'
import { confirmDialog } from '../../lib/platform'
import { languages } from '../../lib/region'
import type { ExcelLink, ExcelLinksController } from '../../links/excelLinks'
import { MathInspectorSection } from '../../math/MathInspectorSection'
import { withKeys } from '../../state/shortcuts'
import { AltTextSection } from '../AltText'
import { UrlField } from '../UrlField'
import type { Moment } from '../smart/choose'
import { Act, ActGrid, BlockRow, ColorDots, Count, FormatPainter, InsertBlock, LookGrid, NamedColors, TabbedBlocks, Tools } from '../blocks'
import { LayerButtons } from '../shapes/LayerButtons'
import { TextFields } from '../shapes/TextFields'
import type { CommentsSection as CommentsSectionType } from './CommentsPanel'
import { AlignButtons, canGroup, ChangeShape, ClipSection, FONTS, HIGHLIGHTS, layerKeys, LayoutSection, LazyShapeMenu, LINE_SPACINGS, LinkedExcelInspectorSection, LinkSection, NEW_SHAPES, PIXELS_PER_INCH, PLACEHOLDERS, PresentSection, runWithCommands, SizeSection, Stepper, tableLooks, type TextPatch, THEME_COLORS, TransitionSection } from './Inspector'
import { TextEntry } from './TextEntry'
import type { AnimatingProps } from './animations/rows'
import { pickedLooks, pickedShapes, pickedText, type Restack } from './arrange'
import { isTable } from './table'
import { useThemeColors } from './themeColors'
import type { Deck, Element } from './types'

const AnimationsSection = lazy(() => import('./animations/AnimationsSection').then((m) => ({ default: m.AnimationsSection })))
const CommentsSection = lazy(() => import('./CommentsPanel').then((m) => ({ default: m.CommentsSection })))
const TableCells = lazy(() => import('./TableCells').then((m) => ({ default: m.TableCells })))
const ChartSection = lazy(() => import('./ChartSection').then((m) => ({ default: m.ChartSection })))
const ChartMenu = lazy(() => import('./ChartSection').then((m) => ({ default: m.ChartMenu })))
const LooksSection = lazy(() => import('./TabbedLooks').then((m) => ({ default: m.LooksSection })))
const EffectsSection = lazy(() => import('./TabbedLooks').then((m) => ({ default: m.EffectsSection })))
const BackgroundFields = lazy(() => import('./LooksSections').then((m) => ({ default: m.BackgroundFields })))

const NONE: string[] = []

const NO_COMMENTS = ['comments']

const COMMENTS = ['comments']
/** What the smart sidebar calls what's selected, and a slide's layout. */
const SELECTED: Partial<Record<Element['type'], string>> = { image: 'image', chart: 'chart', connector: 'line', table: 'table' }
const LAYOUTS: Partial<Record<string, string>> = { title: 'title', ctrTitle: 'title', obj: 'content', tx: 'content', twoObj: 'two', twoTxTwoObj: 'two', secHead: 'section', blank: 'blank' }

export function Inspector({
  deck,
  tabId,
  onInsertImage,
  onInsertTable,
  onInsertVideo,
  onInsertClip,
  onNewSlide,
  onPresent,
  onDeleteSlides,
  onArrange,
  canArrange,
  onCrop,
  onEditImage,
  onPlayVideo,
  excelLinks,
  onOpenExcelModal,
  onOpenExcelSource,
  onOpenMathModal,
  onEditMathModal,
  onEditLayouts,
  comments,
  animating,
}: {
  deck: Deck
  tabId: string
  onInsertImage: () => void
  onInsertTable: (rows: number, cols: number) => void
  onInsertVideo: (url: string) => Promise<boolean>
  onInsertClip: () => Promise<boolean>
  onNewSlide: (anchor: { x: number; y: number }) => void
  onPresent: (from: 'start' | 'slide' | 'presenter') => void
  onDeleteSlides: (indexes: readonly number[]) => void
  onArrange: (how: Restack) => void
  canArrange: (how: Restack) => boolean
  /** Crop the selected picture; null when it can't be cropped. */
  onCrop: (() => void) | null
  /** Open a picture in the Images editor. */
  onEditImage: (id: string) => void
  /** Play a frame's video link on the slide. */
  onPlayVideo: (id: string) => void
  excelLinks: ExcelLinksController
  onOpenExcelModal: () => void
  onOpenExcelSource: (link: ExcelLink) => void
  onOpenMathModal: () => void
  onEditMathModal: (id: string) => void
  onEditLayouts: () => void
  comments: Omit<ComponentProps<typeof CommentsSectionType>, 'engine'>
  animating: AnimatingProps
}) {
  const { engine, slides, activeIndex, selectedSlides } = deck
  const el = deck.selectedElement
  const count = deck.selectedIds.length
  const slide = slides[activeIndex]
  const design = engine.designs[activeIndex - DESIGNS]
  const chart = count === 1 && el?.type === 'chart' ? engine.chartInfo(activeIndex, Number(el.id)) : null

  const selectedSet = new Set(deck.selectedIds)
  const textCount = pickedText(deck.elements, selectedSet).length
  const dressed = pickedLooks(deck.elements, selectedSet)

  const update = (patch: Partial<Element>) => el && engine.run({ cmd: 'setBox', id: Number(el.id), x: patch.x ?? el.x, y: patch.y ?? el.y, w: patch.width ?? el.width, h: patch.height ?? el.height, rot: patch.rotation ?? el.rotation })

  const nothing = count === 0 && !el
  // An equation of Writan's, or one in text as PowerPoint makes them.
  const inText = useEngineSelector(engine, (e) => e.doc.selectedEquation(), '')
  const mathTag = el?.mathTag ?? inText
  const hasText = useEngineSelector(engine, (e) => e.selectedTextJson() !== 'null', false)
  const commented = !!comments.draft || !!slide?.comments?.length
  const typed = useEngineSelector(engine, (e) => (e.state.editing ? (e.state.text?.rects.length ? 'text' : 'caret') : ''), '')
  const onTable = !!el && el.type === 'table'
  const cells = useEngineSelector(engine, (e) => onTable && !!e.state.text?.rects.length, false)
  const moment: Moment = {
    sel: count > 1 ? 'several' : !el ? (selectedSlides.length > 1 ? 'slides' : 'none') : mathTag ? 'equation' : onTable ? (cells ? 'cells' : typed || 'table') : typed || (el.clip ? 'video' : (SELECTED[el.type] ?? 'shape')),
    in: !el || count > 1 ? 'none' : onTable ? 'table' : el.placeholder ? (/title/i.test(el.placeholder) ? 'title' : 'body') : el.type === 'text' ? 'textbox' : typed ? 'shape' : 'none',
    para: LAYOUTS[engine.layouts.find((l) => l.path === slide?.layout)?.type ?? ''] ?? 'other',
  }
  const inserts = (
    <InsertSection
      engine={engine}
      onInsertImage={onInsertImage}
      onInsertTable={onInsertTable}
      onInsertVideo={onInsertVideo}
      onInsertClip={onInsertClip}
      onNewSlide={onNewSlide}
      onOpenExcelModal={onOpenExcelModal}
      onOpenMathModal={onOpenMathModal}
      onComment={comments.actions.add}
      design={design}
      icons={!nothing}
    />
  )
  return (
    <>
      <TabbedBlocks
        kind="pptx"
        asked={[comments.draft]}
        moment={moment}
        wanted={comments.draft ? COMMENTS : NONE}
        names={el ? { object: objectName(el) } : count > 1 ? { object: 'Objects' } : undefined}
        aside={commented ? NONE : NO_COMMENTS}
        blocks={{
          insert: inserts,
          equation: count === 1 && el && mathTag ? <MathInspectorSection mathTag={mathTag} onEdit={() => onEditMathModal(el.id)} /> : null,
          chart:
            el && chart ? (
              <Suspense fallback={null}>
                <ChartSection key={`${activeIndex}:${el.id}`} engine={engine} id={Number(el.id)} chart={chart} />
              </Suspense>
            ) : count === 1 && el?.clip ? (
              <ClipSection engine={engine} id={el.id} clip={el.clip} onPlay={onPlayVideo} />
            ) : null,
          table: count === 1 && el && isTable(el) ? <TableSection deck={deck} el={el} /> : null,
          cells:
            count === 1 && el && isTable(el) ? (
              <Section title="Cells and borders">
                <Suspense fallback={null}>
                  <TableCells engine={engine} />
                </Suspense>
              </Section>
            ) : null,
          text: hasText ? <TextSection engine={engine} count={textCount} /> : null,
          'text-more': hasText ? <TextMoreSection engine={engine} /> : null,
          fill:
            dressed.length > 0 ? (
              <Suspense fallback={null}>
                <LooksSection key={`${activeIndex}:${deck.selectedIds.join()}`} engine={engine} elements={dressed} />
              </Suspense>
            ) : null,
          effects:
            dressed.length > 0 ? (
              <Suspense fallback={null}>
                <EffectsSection key={`${activeIndex}:${deck.selectedIds.join()}`} engine={engine} />
              </Suspense>
            ) : null,
          object:
            count > 1 ? (
              <MultiObjectsSection deck={deck} count={count} onArrange={onArrange} canArrange={canArrange} />
            ) : el ? (
              <ArrangeSection deck={deck} el={el} update={update} onArrange={onArrange} canArrange={canArrange} onCrop={onCrop} onEdit={onEditImage} />
            ) : null,
          [el?.type === 'image' ? 'alt-text' : 'alt-shape']: count === 1 && el?.alt ? <AltTextSection key={`${activeIndex}:${el.id}`} alt={el.alt} onChange={(alt) => engine.run({ cmd: 'altText', id: Number(el.id), alt })} /> : null,
          link: count === 1 && el && !el.clip ? <LinkSection key={`${activeIndex}:${el.id}`} engine={engine} el={el} onPlayVideo={onPlayVideo} /> : null,
          comments: design ? null : (
            <Suspense fallback={null}>
              <CommentsSection engine={engine} {...comments} />
            </Suspense>
          ),
          animations:
            design || !(count || slide?.animated) ? null : (
              <Suspense fallback={null}>
                <AnimationsSection engine={engine} {...animating} />
              </Suspense>
            ),
          slide:
            count === 0 && !el ? (
              design ? (
                <LayoutSection engine={engine} design={design} />
              ) : selectedSlides.length > 1 ? (
                <Section title="Slides" actions={<Count n={selectedSlides.length} />}>
                  <Tools>
                    <IconButton label="Duplicate" onClick={() => engine.run({ cmd: 'duplicateSlides', indexes: selectedSlides })}>
                      <Copy size={15} />
                    </IconButton>
                    <IconButton label="Hide or show in slideshow" onClick={() => engine.run({ cmd: 'toggleHidden', indexes: selectedSlides })}>
                      <EyeOff size={15} />
                    </IconButton>
                    <IconButton label="Delete" onClick={() => onDeleteSlides(selectedSlides)}>
                      <Trash2 size={15} />
                    </IconButton>
                  </Tools>
                  <Suspense fallback={null}>
                    <BackgroundFields key={selectedSlides.join()} engine={engine} indexes={selectedSlides} />
                  </Suspense>
                </Section>
              ) : slide ? (
                <Section title="Slide" actions={<span className="block-count">{`${activeIndex + 1} of ${slides.length}`}</span>}>
                  {engine.layouts.length > 1 && (
                    <SelectField
                      label="Layout"
                      value={slide.layout ?? null}
                      options={engine.layouts.map((l) => ({ value: l.path, label: l.name }))}
                      onChange={(path) => engine.run({ cmd: 'applyLayout', layout: path })}
                    />
                  )}
                  <Suspense fallback={null}>
                    <BackgroundFields key={activeIndex} engine={engine} indexes={selectedSlides} />
                  </Suspense>
                  <BlockRow end={<Switch label="Layout graphics" checked={engine.background(activeIndex).master} onChange={(show) => engine.run({ cmd: 'masterShapes', indexes: [activeIndex], show })} />}>Layout graphics</BlockRow>
                  <Tools>
                    <IconButton label="Duplicate slide" onClick={() => engine.run({ cmd: 'duplicateSlides', indexes: [activeIndex] })}>
                      <Copy size={15} />
                    </IconButton>
                    <IconButton label={slide.hidden ? 'Show slide in slideshow' : 'Hide slide in slideshow'} active={!!slide.hidden} onClick={() => engine.run({ cmd: 'toggleHidden', indexes: [activeIndex] })}>
                      <EyeOff size={15} />
                    </IconButton>
                    <IconButton label="Delete slide" onClick={() => onDeleteSlides([activeIndex])}>
                      <Trash2 size={15} />
                    </IconButton>
                  </Tools>
                </Section>
              ) : null
            ) : null,
          transition:
            count === 0 && !el ? (
              design ? null : selectedSlides.length > 1 ? (
                <TransitionSection deck={deck} indexes={selectedSlides} />
              ) : slide ? (
                <TransitionSection deck={deck} indexes={[activeIndex]} />
              ) : null
            ) : null,
          footers: nothing && slide && (
            <Section title="Footers">
              <FooterFields deck={deck} />
            </Section>
          ),
          'footers-more': nothing && slide && (
            <Section title="Footer options">
              <FooterFields deck={deck} more />
            </Section>
          ),
          design: <DesignSection engine={engine} tabId={tabId} index={activeIndex} />,
          theme: <ThemeSection engine={engine} index={activeIndex} onEditLayouts={design ? null : onEditLayouts} />,
          size: design ? null : <SizeSection engine={engine} width={engine.width} height={engine.height} />,
          'linked-excel': (excelLinks.links.length > 0 || !!el?.linkTag) && (
            <LinkedExcelInspectorSection
              excelLinks={excelLinks}
              activeTag={el?.linkTag}
              onOpenExcelModal={onOpenExcelModal}
              onOpenExcelSource={onOpenExcelSource}
            />
          ),
          present: design ? null : <PresentSection hasSlides={slides.length > 0} onPresent={onPresent} />,
          check: design ? null : <CheckSection doc={{ kind: 'pptx', engine }} />,
        }}
      />
    </>
  )
}

const InsertSection = memo(function InsertSection({
  engine,
  onInsertImage,
  onInsertTable,
  onInsertVideo,
  onInsertClip,
  onNewSlide,
  onOpenExcelModal,
  onOpenMathModal,
  onComment,
  design,
  icons,
}: {
  engine: SlidesEngine
  /** The layout or master shown, if it isn't a slide. */
  design?: DesignInfo
  onInsertImage: () => void
  onInsertTable: (rows: number, cols: number) => void
  onInsertVideo: (url: string) => Promise<boolean>
  onInsertClip: () => Promise<boolean>
  onNewSlide: (anchor: { x: number; y: number }) => void
  onOpenExcelModal: () => void
  onOpenMathModal: () => void
  onComment: () => void
  /** Only icons, to leave room for what's selected. */
  icons: boolean
}) {
  const [shapeMenu, setShapeMenu] = useState<{ x: number; y: number } | null>(null)
  const [placeholderMenu, setPlaceholderMenu] = useState<{ x: number; y: number } | null>(null)
  const [chartMenu, setChartMenu] = useState<{ x: number; y: number } | null>(null)
  const [videoOpen, setVideoOpen] = useState(false)
  const [tableOpen, setTableOpen] = useState(false)
  // What was being put in makes way for what's selected.
  useEffect(() => {
    setTableOpen(false)
    setVideoOpen(false)
  }, [icons])
  return (
    <>
      <InsertBlock icons={icons}>
        <ActGrid icons={icons}>
          <Act icon={<Type size={15} />} label="Text box" onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'insertTextBox' })} />
          <Act
            icon={<Shapes size={15} />}
            label="Shape"
            aria-haspopup="menu"
            onMouseEnter={() => {
              void import('../shapes/ShapeMenu')
              void engine.loadCommands().catch(() => {})
            }}
            onMouseDown={(e) => e.preventDefault()}
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              setShapeMenu({ x: r.left, y: r.bottom + 4 })
            }}
          />
          <Act icon={<Table size={15} />} label="Table" active={tableOpen} onMouseDown={(e) => e.preventDefault()} onClick={() => setTableOpen(!tableOpen)} />
          <Act icon={<ImageIcon size={15} />} label="Image" onMouseDown={(e) => e.preventDefault()} onClick={onInsertImage} />
          <Act
            icon={<ChartColumn size={15} />}
            label="Chart"
            aria-haspopup="menu"
            onMouseEnter={() => {
              void import('./ChartSection')
              void engine.loadCommands().catch(() => {})
            }}
            onMouseDown={(e) => e.preventDefault()}
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              setChartMenu({ x: r.left, y: r.bottom + 4 })
            }}
          />
          <Act icon={<FileSpreadsheet size={15} />} label="From Excel" title="Link a live range or chart from an open Excel workbook" onMouseDown={(e) => e.preventDefault()} onClick={onOpenExcelModal} />
          <Act icon={<Video size={15} />} label="Media" title="A video or sound, from a file or online" active={videoOpen} onMouseDown={(e) => e.preventDefault()} onClick={() => setVideoOpen(!videoOpen)} />
          <Act icon={<Sigma size={15} />} label="Equation" title={withKeys('Insert LaTeX math', 'pptx.math')} onMouseDown={(e) => e.preventDefault()} onClick={onOpenMathModal} />
          {!design && <Act icon={<MessageSquarePlus size={15} />} label="Comment" aria-label="Insert comment" title={withKeys('Add comment', 'pptx.comment')} onMouseDown={(e) => e.preventDefault()} onClick={onComment} />}
          {!design && (
            <Act
              icon={<Plus size={15} />}
              label="Slide"
              title={withKeys('New slide', 'pptx.new-slide')}
              aria-haspopup="menu"
              onMouseDown={(e) => e.preventDefault()}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                onNewSlide({ x: r.left, y: r.bottom + 4 })
              }}
            />
          )}
          {design && !design.master && (
            <Act
              icon={<LayoutTemplate size={15} />}
              label="Placeholder"
              aria-haspopup="menu"
              onMouseDown={(e) => e.preventDefault()}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                setPlaceholderMenu({ x: r.left, y: r.bottom + 4 })
              }}
            />
          )}
        </ActGrid>
        {tableOpen && (
          <TableSizePicker
            max={{ rows: 12, cols: 10 }}
            onPick={(rows, cols) => {
              setTableOpen(false)
              onInsertTable(rows, cols)
            }}
          />
        )}
        {videoOpen && (
          <>
            <ActGrid columns={1}>
              <Act icon={<FileVideo size={15} />} label="Video or sound file" onClick={() => void onInsertClip().then((done) => done && setVideoOpen(false))} />
            </ActGrid>
            <UrlField
              placeholder="Paste a YouTube or Vimeo link"
              submitLabel="Add"
              autoFocus
              onSubmit={async (url) => {
                if (await onInsertVideo(url)) setVideoOpen(false)
              }}
            />
          </>
        )}
      </InsertBlock>
      {placeholderMenu && design && (
        <PopoverMenu
          anchor={placeholderMenu}
          onClose={() => setPlaceholderMenu(null)}
          items={PLACEHOLDERS.map<MenuEntry>(({ kind, label }) => ({
            label,
            disabled: kind === 'title' && design.placeholders.some((p) => p === 'title' || p === 'ctrTitle'),
            onSelect: () => runWithCommands(engine, { cmd: 'insertPlaceholder', kind }),
          }))}
        />
      )}
      {chartMenu && (
        <Suspense fallback={null}>
          <ChartMenu anchor={chartMenu} engine={engine} onClose={() => setChartMenu(null)} />
        </Suspense>
      )}
      {shapeMenu && (
        <LazyShapeMenu
          engine={engine}
          anchor={shapeMenu}
          groups={NEW_SHAPES}
          onPick={({ preset, ends }, { square }) => engine.run({ cmd: 'insertShape', preset, square, ends })}
          onClose={() => setShapeMenu(null)}
        />
      )}
    </>
  )
})

/** The theme a slide, layout or master is on, for every slide on it. */
function useTheme(engine: SlidesEngine, index: number) {
  const json = useEngineSelector(engine, (e) => e.themeAtJson(index), '')
  return useMemo(() => (json ? (JSON.parse(json) as SlidesEngine['theme']) : null), [json])
}

/** The theme's colors, and the way to the layouts. */
const ThemeSection = memo(function ThemeSection({ engine, index, onEditLayouts }: { engine: SlidesEngine; index: number; onEditLayouts: (() => void) | null }) {
  const theme = useTheme(engine, index)
  if (!theme) return null
  return (
    <>
      <Section title="Theme colors">
        <NamedColors label="Theme colors" colors={THEME_COLORS.map((c) => ({ ...c, hex: theme.colors[c.key] }))} onChange={(slot, hex) => runWithCommands(engine, { cmd: 'themeColor', index, slot, hex })} />
      </Section>
      {onEditLayouts && (
        <Section title="Slide layouts">
          <ActGrid columns={1}>
            <Act icon={<LayoutTemplate size={15} />} label="Edit slide master and layouts" onClick={onEditLayouts} />
          </ActGrid>
        </Section>
      )}
    </>
  )
})

/** The whole presentation's theme, and that theme's fonts. */
const DesignSection = memo(function DesignSection({ engine, tabId, index }: { engine: SlidesEngine; tabId: string; index: number }) {
  const theme = useTheme(engine, index)
  const [themeMenu, setThemeMenu] = useState<{ x: number; y: number; opener: HTMLButtonElement } | null>(null)
  const [themeError, setThemeError] = useState(false)
  const shared = useCollab((s) => Boolean(s[tabId]))
  const font = (which: 'heading' | 'body', label: string) =>
    theme && (
      <SelectField
        value={theme[which] || null}
        label={label}
        options={Array.from(new Set([theme.heading, theme.body, ...FONTS].filter(Boolean))).map((f) => ({ value: f, label: f }))}
        onChange={(name) => runWithCommands(engine, { cmd: 'themeFont', index, which, name })}
      />
    )
  return (
    <Section title="Theme">
      <ActGrid columns={1}>
        <Act
          icon={<Palette size={15} />}
          label="Change theme"
          end={<ChevronDown size={14} className="act-end" />}
          aria-haspopup="menu"
          aria-expanded={!!themeMenu}
          disabled={shared}
          title={shared ? 'Themes can’t be changed while sharing' : undefined}
          onMouseEnter={() => engine.preloadThemes()}
          onClick={(e) => {
            engine.preloadThemes()
            const r = e.currentTarget.getBoundingClientRect()
            setThemeMenu({ x: r.right, y: r.bottom + 4, opener: e.currentTarget })
          }}
        />
      </ActGrid>
      {font('heading', 'Headings')}
      {font('body', 'Body')}
      {themeMenu && (
        <PopoverMenu
          anchor={{ ...themeMenu, align: 'end' }}
          opener={themeMenu.opener}
          items={engine.themes.map((name) => ({
            label: name,
            onSelect: () => {
              try {
                const res = engine.applyTheme(name)
                if (res instanceof Promise) void res.then(() => setThemeError(false), () => setThemeError(true))
                else setThemeError(false)
              } catch {
                setThemeError(true)
              }
            },
          }))}
          onClose={() => setThemeMenu(null)}
        />
      )}
      {themeError && <p role="alert" className="ed-empty">Couldn’t apply the theme.</p>}
    </Section>
  )
})

function TableSection({ deck, el }: { deck: Deck; el: Element }) {
  const { engine } = deck
  const data = el.table
  const looks = tableLooks(deck)
  if (!data) return null
  const look = looks.find((l) => l.style === data.style)
  const header = data.header
  const banded = data.banded
  const op = (op: string, value?: string | number) => engine.run({ cmd: 'table', op, value: value == null ? null : String(value) })
  const resize = async (what: 'rows' | 'columns', count: number) => {
    const [line, holdsText] = what === 'rows' ? ['row', data.lastRowText] : ['column', data.lastColumnText]
    if (count < data[what] && holdsText) {
      if (!(await confirmDialog('The text in it is deleted too.', { title: `Delete the last ${line}?`, okLabel: 'Delete', danger: true }))) return
      // Someone sharing the presentation may have changed the table in the meantime.
      const now = engine.elements.find((x) => x.id === el.id)?.table
      if (engine.state.frames[0] !== el.id || now?.[what] !== data[what]) return
    }
    op(what === 'rows' ? 'rows' : 'cols', count)
  }

  return (
    <Section title="Table" actions={<span className="block-count">{`${data.rows} × ${data.columns}`}</span>}>
      <LookGrid
        label="Table styles"
        looks={looks.map((l) => ({
          id: l.id,
          name: l.label,
          label: `${l.label} table style`,
          on: look?.id === l.id,
          picture: (
            <>
              <span style={{ background: l.header, borderBottom: l.open ? `1.5px solid ${l.text}` : undefined }} />
              <span style={{ background: l.band, boxShadow: `inset 0 -1px ${l.line}` }} />
              <span style={{ background: l.body, boxShadow: `inset 0 -1px ${l.line}` }} />
              <span style={{ background: l.band }} />
            </>
          ),
          onPick: () => op('style', l.style),
        }))}
      />
      <div className="grid-2">
        <Button className={header ? 'active-chip' : ''} onClick={() => op('header')}>
          Header row
        </Button>
        <Button className={banded ? 'active-chip' : ''} onClick={() => op('banded')}>
          Banded rows
        </Button>
      </div>
      <div className="grid-2">
        <Stepper label="Rows" value={data.rows} min={1} max={50} onChange={(n) => void resize('rows', n)} />
        <Stepper label="Columns" value={data.columns} min={1} max={20} onChange={(n) => void resize('columns', n)} />
      </div>
    </Section>
  )
}

/** Text styling for the words or cells being edited, or everything selected that holds text (one undo step). */
const TextSection = memo(function TextSection({ engine, count }: { engine: SlidesEngine; count: number }) {
  const json = useEngineSelector(engine, (e) => e.selectedTextJson(), 'null')
  const style = useMemo(() => JSON.parse(json) as SelectedText | null, [json])
  const theme = useThemeColors(engine)
  const [highlighting, setHighlighting] = useState(false)
  if (!style) return null
  const set = (patch: TextPatch) => engine.run({ cmd: 'textStyle', patch })
  const fonts = Array.from(new Set([engine.theme.body, engine.theme.heading, ...FONTS].filter(Boolean)))
  return (
    <>
      <Section
        title="Text"
        actions={count > 1 && <Count n={count} />}
      >
        <TextFields
          look={style}
          theme={theme}
          fonts={fonts}
          onChange={set}
          before={<FormatPainter engine={engine} />}
          beside={
            <IconButton label="Highlight" size="sm" active={highlighting || (!!style.highlight && style.highlight !== 'none')} aria-expanded={highlighting} onMouseDown={(e) => e.preventDefault()} onClick={() => setHighlighting(!highlighting)}>
              <Highlighter size={14} />
            </IconButton>
          }
          after={
            <>
              <IconButton label="Superscript" active={style.script === 'super'} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ script: style.script === 'super' ? 'none' : 'super' })}>
                <Superscript size={15} />
              </IconButton>
              <IconButton label="Subscript" active={style.script === 'sub'} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ script: style.script === 'sub' ? 'none' : 'sub' })}>
                <Subscript size={15} />
              </IconButton>
              <IconButton label="Bulleted list" onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'bullets', kind: 'bullet' })}>
                <List size={15} />
              </IconButton>
              <IconButton label="Numbered list" onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'bullets', kind: 'numbered' })}>
                <ListOrdered size={15} />
              </IconButton>
              <IconButton label="Decrease indent" disabled={style.level === 0} onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'listLevel', by: -1 })}>
                <IndentDecrease size={15} />
              </IconButton>
              <IconButton label="Increase indent" disabled={style.level === 8} onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'listLevel', by: 1 })}>
                <IndentIncrease size={15} />
              </IconButton>
            </>
          }
        />
        {highlighting && (
          <ColorDots label="Highlight" value={style.highlight} colors={HIGHLIGHTS} onChange={(hex) => set({ highlight: `#${hex}` })}>
            <IconButton label="No highlight" size="sm" onMouseDown={(e) => e.preventDefault()} onClick={() => set({ highlight: 'none' })}>
              <SquareDashed size={14} />
            </IconButton>
          </ColorDots>
        )}
      </Section>
    </>
  )
})

/** The rest of a text's settings: spacing, and a box's columns. */
const TextMoreSection = memo(function TextMoreSection({ engine }: { engine: SlidesEngine }) {
  const json = useEngineSelector(engine, (e) => e.selectedTextJson(), 'null')
  const style = useMemo(() => JSON.parse(json) as SelectedText | null, [json])
  if (!style) return null
  const set = (patch: TextPatch) => engine.run({ cmd: 'textStyle', patch })
  const spacing = style.lineSpacing === null ? null : String(style.lineSpacing)
  const points = (label: string, key: 'spaceBefore' | 'spaceAfter') => <NumberField label={label} suffix="pt" value={style[key]} min={0} max={1584} precision={1} onCommit={(v) => set({ [key]: v })} />
  return (
    <Section title="Spacing and columns">
      <SelectField
        label="Line spacing"
        value={spacing}
        placeholder="Mixed"
        options={[...new Set([...LINE_SPACINGS.map(String), ...(spacing ? [spacing] : [])])].sort((a, b) => parseFloat(a) - parseFloat(b)).map((v) => ({ value: v, label: v }))}
        onChange={(v) => set({ lineSpacing: Number(v) })}
      />
      <div className="ed-pair">
        {points('Before', 'spaceBefore')}
        {points('After', 'spaceAfter')}
      </div>
      {style.columns !== undefined && (
        <div className="ed-pair">
          <NumberField label="Columns" value={style.columns} min={1} max={16} onCommit={(count) => engine.run({ cmd: 'textColumns', count: Math.round(count), gap: null })} />
          {style.columns !== 1 && <NumberField label="Gap" suffix="pt" value={style.columnGap ?? null} min={0} max={1584} precision={1} onCommit={(gap) => engine.run({ cmd: 'textColumns', count: null, gap })} />}
        </div>
      )}
    </Section>
  )
})

/** What the block with an object's place is called. */
function objectName(el: Element) {
  if (el.clip || el.type === 'chart' || el.type === 'table') return 'Position and size'
  return el.type === 'text' ? 'Text box' : el.type[0].toUpperCase() + el.type.slice(1)
}

function ArrangeSection({
  deck,
  el,
  update,
  onArrange,
  canArrange,
  onCrop,
  onEdit,
}: {
  deck: Deck
  el: Element
  update: (patch: Partial<Element>) => void
  onArrange: (how: Restack) => void
  canArrange: (how: Restack) => boolean
  onCrop: (() => void) | null
  onEdit: (id: string) => void
}) {
  const { engine } = deck
  // A picture keeps its proportions, as dragging its handles does.
  const picture = el.type === 'image' && el.width > 0 && el.height > 0
  const inches = (label: string, pixels: number, set: (pixels: number) => void, least?: number) => (
    <NumberField label={label} suffix="in" value={pixels / PIXELS_PER_INCH} precision={2} step={0.1} min={least && least / PIXELS_PER_INCH} onCommit={(v) => set(v * PIXELS_PER_INCH)} />
  )
  return (
    <Section title={objectName(el)}>
      <div className="grid-2">
        {inches('X', el.x, (x) => update({ x }))}
        {inches('Y', el.y, (y) => update({ y }))}
        {inches('W', el.width, (width) => update(picture ? { width, height: Math.max(1, (el.height * width) / el.width) } : { width }), 1)}
        {inches('H', el.height, (height) => update(picture ? { height, width: Math.max(1, (el.width * height) / el.height) } : { height }), 1)}
        {/* PowerPoint doesn't turn these. */}
        {el.type !== 'chart' && el.type !== 'table' && (
          <>
            <NumberField label="∠" value={el.rotation ?? 0} suffix="°" onCommit={(r) => update({ rotation: ((r % 360) + 360) % 360 })} />
            <div className="block-tools">
              {(el.type === 'image' || el.type === 'connector') && <FormatPainter engine={engine} />}
              <IconButton label="Flip horizontally" onClick={() => engine.run({ cmd: 'flip', horizontal: true })}>
                <FlipHorizontal2 size={15} />
              </IconButton>
              <IconButton label="Flip vertically" onClick={() => engine.run({ cmd: 'flip', horizontal: false })}>
                <FlipVertical2 size={15} />
              </IconButton>
            </div>
          </>
        )}
      </div>
      <AlignButtons engine={engine} toSlide />
      <LayerButtons onArrange={onArrange} canArrange={canArrange} keys={layerKeys}>
        {!el.mathTag && ['shape', 'text', 'connector'].includes(el.type) && <ChangeShape engine={engine} line={el.type === 'connector'} />}
      </LayerButtons>
      {(el.type === 'image' || el.type === 'group') && (
        <ActGrid fit>
          {el.type === 'image' && <Act icon={<Crop size={15} />} label="Crop" disabled={!onCrop} title={onCrop ? 'Crop' : 'A rotated or flipped picture can’t be cropped here'} onClick={() => onCrop?.()} />}
          {el.type === 'image' && el.media && !el.clip && !el.linkTag && !el.mathTag && <Act icon={<Pencil size={15} />} label="Edit image" title="Edit in the Images editor" onClick={() => onEdit(el.id)} />}
          {el.type === 'image' && !el.mathTag && <ChangeShape engine={engine} picture />}
          {el.type === 'group' && <Act icon={<Ungroup size={15} />} label="Ungroup" onClick={() => engine.run({ cmd: 'ungroup' })} title={withKeys('Ungroup', 'pptx.ungroup')} />}
        </ActGrid>
      )}
    </Section>
  )
}

function MultiObjectsSection({ deck, count, onArrange, canArrange }: { deck: Deck; count: number; onArrange: (how: Restack) => void; canArrange: (how: Restack) => boolean }) {
  const { engine } = deck
  const [toSlide, setToSlide] = useState(false)
  return (
    <Section title="Objects" actions={<Count n={count} />}>
      <div className="grid-2">
        <Button disabled={count < 2 || !canGroup(engine)} onClick={() => engine.run({ cmd: 'group' })} title={withKeys('Group', 'pptx.group')}>
          <Group size={14} /> Group
        </Button>
        <Button variant="danger" onClick={() => engine.run({ cmd: 'delete' })}>
          <Trash2 size={14} /> Delete
        </Button>
      </div>
      <Segmented
        value={toSlide ? 'slide' : 'each'}
        onChange={(v) => setToSlide(v === 'slide')}
        options={[
          { value: 'each', label: 'To each other', title: 'Line the objects up with each other' },
          { value: 'slide', label: 'To slide', title: 'Line the objects up with the slide' },
        ]}
      />
      <AlignButtons engine={engine} toSlide={toSlide} />
      <div className="grid-2">
        <Button disabled={count < 3} onClick={() => engine.run({ cmd: 'distribute', horizontal: true })}>
          Space across
        </Button>
        <Button disabled={count < 3} onClick={() => engine.run({ cmd: 'distribute', horizontal: false })}>
          Space down
        </Button>
      </div>
      <LayerButtons onArrange={onArrange} canArrange={canArrange} keys={layerKeys}>
        {pickedShapes(deck.elements, new Set(deck.selectedIds)).some((el) => el.type !== 'connector') && <ChangeShape engine={engine} />}
      </LayerButtons>
    </Section>
  )
}

/** What's at the bottom of the picked slides, or with `more` how that's numbered, dated and shared with the others. */
function FooterFields({ deck, more }: { deck: Deck; more?: boolean }) {
  const { engine, slides, selectedSlides: indexes } = deck
  const picked = indexes.map((i) => slides[i]).filter(Boolean)
  const first = picked[0]
  if (!first) return null
  const { date, footer } = first.footers
  const show = (what: Partial<Footers>, on: readonly number[] = indexes) => engine.run({ cmd: 'footers', indexes: [...on], show: what })
  const lang = date?.lang ?? languages()[0] ?? 'en-US'
  const today = (format: string) => ({ format, text: dateField(format, lang) ?? '', lang })
  const format = date?.format === 'datetimeFigureOut' ? 'datetime1' : (date?.format ?? 'fixed')
  const numbered = picked.every((s) => s.footers.number)
  const dated = picked.every((s) => s.footers.date)
  if (!more)
    return (
      <>
        <BlockRow end={<Switch label="Slide number" checked={numbered} onChange={(number) => show({ number })} />}>Slide number</BlockRow>
        <BlockRow end={<Switch label="Date" checked={dated} onChange={(on) => show({ date: on ? today('datetime1') : null })} />}>Date</BlockRow>
        <TextEntry label="Footer text" caption="Footer" value={picked.every((s) => s.footers.footer === footer) ? (footer ?? '') : ''} commit={(text) => show({ footer: text || null })} />
        <ActGrid columns={1}>
          <Act
            icon={<Copy size={15} />}
            label="Use on every slide"
            disabled={slides.length < 2}
            onClick={() => show(first.footers, slides.flatMap((s, i) => (s.title && !engine.footersOnTitles ? [] : [i])))}
          />
        </ActGrid>
      </>
    )
  return (
    <>
      <NumberField label="First slide number" value={engine.firstNumber} min={0} max={9999} onCommit={(number) => engine.run({ cmd: 'firstNumber', number: Math.round(number) })} />
      {dated && date && (
        <SelectField
          label="Date"
          value={format}
          options={[...DATE_FIELDS.map((f) => ({ value: f, label: dateField(f, lang) ?? f })), { value: 'fixed', label: 'Fixed date' }]}
          onChange={(f) => show({ date: f === 'fixed' ? { format: null, text: dateField(format, lang) ?? date.text } : today(f) })}
        />
      )}
      {dated && date && format === 'fixed' && <TextEntry label="Date text" value={date.text} commit={(text) => show({ date: { format: null, text } })} />}
      <BlockRow end={<Switch label="On title slides" checked={engine.footersOnTitles} onChange={(on) => engine.run({ cmd: 'footersOnTitles', on })} />}>On title slides</BlockRow>
    </>
  )
}
