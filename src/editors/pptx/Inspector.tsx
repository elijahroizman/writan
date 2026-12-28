import {
  AlignCenter,
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignJustify,
  AlignLeft,
  AlignRight,
  AlignStartHorizontal,
  AlignStartVertical,
  ArrowDownToLine,
  ArrowUpToLine,
  Bold,
  BringToFront,
  ChevronDown,
  ChartColumn,
  Copy,
  Crop,
  EyeOff,
  FileSpreadsheet,
  FlipHorizontal2,
  FlipVertical2,
  Group,
  Image as ImageIcon,
  Italic,
  LayoutTemplate,
  List,
  Palette,
  Pencil,
  ListOrdered,
  Minus,
  MonitorPlay,
  MoveDown,
  MoveUp,
  Play,
  Plus,
  SendToBack,
  Shapes,
  Sigma,
  Strikethrough,
  Table,
  Trash2,
  Type,
  Underline,
  Ungroup,
  Video,
} from 'lucide-react'
import type { ReactNode } from 'react'
import { lazy, memo, Suspense, useEffect, useMemo, useState, type ComponentProps } from 'react'
import { useCollab } from '../../collab/state'
import { useEngineSelector } from '../../engine/selector'
import { loadImage } from './loadImage'
import { pickImages, showError } from '../../lib/platform'
import { Act, ActGrid, BlockRow, Count, FormatPainter, InspectorBlocks, NamedColors, Tools } from '../blocks'
import { UrlField } from '../UrlField'
import { AltTextSection } from '../AltText'
import { CheckSection } from '../../check/CheckSection'
import type { MenuEntry } from '../../components/ui'
import { withKeys } from '../../state/shortcuts'
import { Button, ColorField, IconButton, normalizeHex, NumberField, PopoverMenu, Section, Segmented, SelectField, Switch, TableSizePicker, TextField } from '../../components/ui'
import { selectorEqual } from '../../engine/selector'
import type { Restack } from './arrange'
import { pickedShapes, pickedText } from './arrange'
import { SlideImage } from '../../engine/slides/SlideImage'
import { SlideSwap } from './SlideSwap'
import type { TableLook } from './table'
import { TABLE_LOOKS, isTable, themeLook } from './table'
import { DIRECTIONS, TRANSITIONS, changeTransition } from './transitions'
import { parseVideoLink } from './video'
import type { Deck, Element, Transition } from './types'
import type { Background, ChartInfo, ChartTable, DesignInfo, Footers, ShapeLook, SlidesEngine, TextLook } from '../../engine/slides/engine'
import { DESIGNS } from '../../engine/slides/engine'
import { DATE_FIELDS, dateField } from '../../engine/dates'
import { languages } from '../../lib/region'
import { LinkedExcelSection } from '../../links/LinkedExcelSection'
import type { ExcelLink, ExcelLinksController } from '../../links/excelLinks'
import { MathInspectorSection } from '../../math/MathInspectorSection'
import { CHART_KINDS, pasted, tableOf, withoutRow, withRow, withSeries, type DataCell } from './chartKinds'
import { ShapeMenu } from '../shapes/ShapeMenu'
import { ACTION_BUTTONS, LINES, SHAPE_GROUPS } from '../shapes/shapes'
import type { AnimatingProps } from './animations/rows'
import { CommentsSection } from './CommentsPanel'
import { hasText } from './types'

const AnimationsSection = lazy(() => import('./animations/AnimationsSection').then((m) => ({ default: m.AnimationsSection })))

type TextStyle = Partial<TextLook>
type ShapeStyle = Partial<ShapeLook>

const NEW_SHAPES = [LINES, ...SHAPE_GROUPS, ACTION_BUTTONS]

const FONTS = ['Helvetica Neue', 'Arial', 'Avenir Next', 'Calibri', 'Futura', 'Georgia', 'Gill Sans', 'Inter', 'Menlo', 'Times New Roman', 'Verdana']
const SWATCHES = ['FFFFFF', '000000', '6B6B70', '4F8CFF', 'FF8A3D', 'F2555A', '3ECF8E', 'A98BFF', 'F5A524']

export function Inspector({
  deck,
  tabId,
  onInsertImage,
  onInsertTable,
  onInsertVideo,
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
  comments: Omit<ComponentProps<typeof CommentsSection>, 'engine'>
  animating: AnimatingProps
}) {
  const { engine, slides, activeIndex, selectedSlides } = deck
  const el = deck.selectedElement
  const count = deck.selectedIds.length
  const slide = slides[activeIndex]
  const design = engine.designs[activeIndex - DESIGNS]
  const chart = count === 1 && el?.type === 'chart' ? engine.chartInfo(activeIndex, Number(el.id)) : null

  const update = (patch: Partial<Element>) => el && engine.run({ cmd: 'setBox', id: Number(el.id), x: patch.x ?? el.x, y: patch.y ?? el.y, w: patch.width ?? el.width, h: patch.height ?? el.height, rot: patch.rotation ?? el.rotation })

  return (
    <>
      <InspectorBlocks
        kind="pptx"
        blocks={{
          insert: (
            <InsertSection
              engine={engine}
              onInsertImage={onInsertImage}
              onInsertTable={onInsertTable}
              onInsertVideo={onInsertVideo}
              onNewSlide={onNewSlide}
              onOpenExcelModal={onOpenExcelModal}
              onOpenMathModal={onOpenMathModal}
              design={design}
            />
          ),
          equation: count === 1 && el ? <MathInspectorSection mathTag={el.mathTag} onEdit={() => onEditMathModal(el.id)} /> : null,
          chart: el && chart ? <ChartSection key={`${activeIndex}:${el.id}`} engine={engine} id={Number(el.id)} chart={chart} /> : null,
          table: count === 1 && el && isTable(el) ? <TableSection deck={deck} el={el} /> : null,
          text:
            count > 1 ? (
              <GroupTextSection deck={deck} />
            ) : el ? (
              el.type === 'group' ? (
                <GroupTextSection deck={deck} />
              ) : !el.mathTag && hasText(el) ? (
                <TextSection engine={engine} textStyle={el.textStyle} themeBody={engine.theme.body} themeHeading={engine.theme.heading} />
              ) : null
            ) : null,
          fill:
            count > 1 ? (
              <GroupFillSection deck={deck} />
            ) : el && !el.mathTag && (el.type === 'shape' || el.type === 'text' || el.type === 'connector') ? (
              <FillSection engine={engine} shapeStyle={el.shapeStyle} />
            ) : null,
          object:
            count > 1 ? (
              <MultiObjectsSection deck={deck} count={count} onArrange={onArrange} canArrange={canArrange} />
            ) : el ? (
              <>
                <ArrangeSection deck={deck} el={el} update={update} onArrange={onArrange} canArrange={canArrange} onCrop={onCrop} onEdit={onEditImage} />
                {el.alt && <AltTextSection key={`${activeIndex}:${el.id}`} alt={el.alt} open={el.type === 'image'} onChange={(alt) => engine.run({ cmd: 'altText', id: Number(el.id), alt })} />}
              </>
            ) : null,
          link: count === 1 && el ? <LinkSection engine={engine} elId={el.id} url={el.link?.url} onPlayVideo={onPlayVideo} /> : null,
          comments: design ? null : <CommentsSection engine={engine} {...comments} />,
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
                  <BackgroundFields key={selectedSlides.join()} engine={engine} indexes={selectedSlides} />
                </Section>
              ) : slide ? (
                <Section title="Slide" actions={<span className="block-count">{`${activeIndex + 1} of ${slides.length}`}</span>}>
                  {engine.layouts.length > 1 && (
                    <SelectField
                      value={slide.layout ?? null}
                      options={engine.layouts.map((l) => ({ value: l.path, label: l.name }))}
                      onChange={(path) => engine.run({ cmd: 'applyLayout', layout: path })}
                    />
                  )}
                  <Tools>
                    <IconButton label="Duplicate" onClick={() => engine.run({ cmd: 'duplicateSlides', indexes: [activeIndex] })}>
                      <Copy size={15} />
                    </IconButton>
                    <IconButton label="Move up" disabled={activeIndex === 0} onClick={() => engine.run({ cmd: 'moveSlide', from: activeIndex, to: activeIndex - 1 })}>
                      <ArrowUpToLine size={15} />
                    </IconButton>
                    <IconButton label="Move down" disabled={activeIndex >= slides.length - 1} onClick={() => engine.run({ cmd: 'moveSlide', from: activeIndex, to: activeIndex + 1 })}>
                      <ArrowDownToLine size={15} />
                    </IconButton>
                    <IconButton label={slide.hidden ? 'Show slide in slideshow' : 'Hide slide in slideshow'} active={!!slide.hidden} onClick={() => engine.run({ cmd: 'toggleHidden', indexes: [activeIndex] })}>
                      <EyeOff size={15} />
                    </IconButton>
                    <IconButton label="Delete" onClick={() => onDeleteSlides([activeIndex])}>
                      <Trash2 size={15} />
                    </IconButton>
                  </Tools>
                  <BackgroundFields key={activeIndex} engine={engine} indexes={selectedSlides} />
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
          footers: count === 0 && !el && slide ? <FooterSection deck={deck} indexes={selectedSlides} /> : null,
          design: (
            <>
              <DesignSection engine={engine} tabId={tabId} onEditLayouts={design ? null : onEditLayouts} />
              {count === 0 && !el && <ThemeSection engine={engine} index={activeIndex} />}
            </>
          ),
          size: count === 0 && !el && !design ? <SizeSection engine={engine} width={engine.width} height={engine.height} /> : null,
          'linked-excel': (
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
  onNewSlide,
  onOpenExcelModal,
  onOpenMathModal,
  design,
}: {
  engine: SlidesEngine
  /** The layout or master shown, if it isn't a slide. */
  design?: DesignInfo
  onInsertImage: () => void
  onInsertTable: (rows: number, cols: number) => void
  onInsertVideo: (url: string) => Promise<boolean>
  onNewSlide: (anchor: { x: number; y: number }) => void
  onOpenExcelModal: () => void
  onOpenMathModal: () => void
}) {
  const [shapeMenu, setShapeMenu] = useState<{ x: number; y: number } | null>(null)
  const [placeholderMenu, setPlaceholderMenu] = useState<{ x: number; y: number } | null>(null)
  const [chartMenu, setChartMenu] = useState<{ x: number; y: number } | null>(null)
  const [videoOpen, setVideoOpen] = useState(false)
  const [tableOpen, setTableOpen] = useState(false)
  return (
    <>
      <Section title="Insert">
        <ActGrid>
          <Act icon={<Type size={15} />} label="Text box" onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'insertTextBox' })} />
          <Act
            icon={<Shapes size={15} />}
            label="Shape"
            aria-haspopup="menu"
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
            onMouseDown={(e) => e.preventDefault()}
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              setChartMenu({ x: r.left, y: r.bottom + 4 })
            }}
          />
          <Act icon={<FileSpreadsheet size={15} />} label="Excel" title="Link a live range or chart from an open Excel workbook" onMouseDown={(e) => e.preventDefault()} onClick={onOpenExcelModal} />
          <Act icon={<Video size={15} />} label="Video" active={videoOpen} onMouseDown={(e) => e.preventDefault()} onClick={() => setVideoOpen(!videoOpen)} />
          <Act icon={<Sigma size={15} />} label="Equation" title={withKeys('Insert LaTeX math', 'pptx.math')} onMouseDown={(e) => e.preventDefault()} onClick={onOpenMathModal} />
          {!design && (
            <Act
              icon={<Plus size={15} />}
              label="Slide"
              title="New slide"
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
          <UrlField
            placeholder="Paste a YouTube or Vimeo link"
            submitLabel="Add"
            autoFocus
            onSubmit={async (url) => {
              if (await onInsertVideo(url)) setVideoOpen(false)
            }}
          />
        )}
      </Section>
      {placeholderMenu && design && (
        <PopoverMenu
          anchor={placeholderMenu}
          onClose={() => setPlaceholderMenu(null)}
          items={PLACEHOLDERS.map<MenuEntry>(({ kind, label }) => ({
            label,
            disabled: kind === 'title' && design.placeholders.some((p) => p === 'title' || p === 'ctrTitle'),
            onSelect: () => engine.run({ cmd: 'insertPlaceholder', kind }),
          }))}
        />
      )}
      {chartMenu && (
        <PopoverMenu
          anchor={chartMenu}
          onClose={() => setChartMenu(null)}
          items={CHART_KINDS.map<MenuEntry>(({ kind, grouping, label }) => ({ label, onSelect: () => engine.run({ cmd: 'insertChart', kind, grouping }) }))}
        />
      )}
      {shapeMenu && (
        <ShapeMenu
          anchor={shapeMenu}
          groups={NEW_SHAPES}
          draw={(w, h) => engine.doc.shapeOutlines(w, h)}
          onPick={({ preset, ends }, { square }) => engine.run({ cmd: 'insertShape', preset, square, ends })}
          onClose={() => setShapeMenu(null)}
        />
      )}
    </>
  )
})

/** Makes shapes and pictures into another shape, or a line into another line. */
function ChangeShape({ engine, line, picture }: { engine: SlidesEngine; line?: boolean; picture?: boolean }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null)
  return (
    <>
      <Act
        icon={<Shapes size={15} />}
        label={picture ? 'Crop to shape' : line ? 'Change line' : 'Change shape'}
        aria-haspopup="menu"
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          setMenu({ x: r.left, y: r.bottom + 4 })
        }}
      />
      {menu && (
        <ShapeMenu
          anchor={menu}
          groups={line ? [{ ...LINES, shapes: LINES.shapes.filter((s) => !s.ends) }] : SHAPE_GROUPS}
          draw={(w, h) => engine.doc.shapeOutlines(w, h)}
          onPick={({ preset }) => engine.run({ cmd: 'changeShape', preset })}
          onClose={() => setMenu(null)}
        />
      )}
    </>
  )
}

/** Whether the picked shapes can be grouped: a layout's placeholders have to stay its own. */
export const canGroup = (engine: SlidesEngine) => !engine.onDesigns || !engine.elements.some((el) => el.placeholder && engine.state.frames.includes(el.id))

/** Where a layout is among its master's, and how many those are. */
export function placeOfLayout(engine: SlidesEngine, index: number) {
  const at = index - DESIGNS
  const master = engine.designs.findLastIndex((d, i) => d.master && i <= at)
  const next = engine.designs.findIndex((d, i) => d.master && i > master)
  return { at: at - master - 1, count: (next < 0 ? engine.designs.length : next) - master - 1 }
}

/** Where a master is among them, and how many there are. */
export const placeOfMaster = (engine: SlidesEngine, index: number) => engine.designs.filter((d) => d.master && d.index < index).length
export const masterCount = (engine: SlidesEngine) => engine.designs.filter((d) => d.master).length

export const addMaster = (engine: SlidesEngine) => void engine.newMaster().catch(() => showError('The files for it couldn’t be read.', 'Couldn’t add a master'))

const THEME_COLORS = [
  { key: 'dk1', name: 'Text 1' },
  { key: 'lt1', name: 'Background 1' },
  { key: 'dk2', name: 'Text 2' },
  { key: 'lt2', name: 'Background 2' },
  ...[1, 2, 3, 4, 5, 6].map((n) => ({ key: `accent${n}`, name: `Accent ${n}` })),
  { key: 'hlink', name: 'Link' },
  { key: 'folHlink', name: 'Followed link' },
]

/** The colors and fonts of the theme a slide, layout or master is on, for every slide on it. */
const ThemeSection = memo(function ThemeSection({ engine, index }: { engine: SlidesEngine; index: number }) {
  const json = useEngineSelector(engine, (e) => (e.slideAt(index) ? e.doc.themeAt(index) : ''), '')
  const theme = useMemo(() => (json ? (JSON.parse(json) as SlidesEngine['theme']) : null), [json])
  if (!theme) return null
  const font = (which: 'heading' | 'body', label: string) => (
    <SelectField
      value={theme[which] || null}
      label={label}
      options={Array.from(new Set([theme.heading, theme.body, ...FONTS].filter(Boolean))).map((f) => ({ value: f, label: f }))}
      onChange={(name) => engine.run({ cmd: 'themeFont', index, which, name })}
    />
  )
  return (
    <Section title="Theme colors and fonts" collapsible defaultOpen={false}>
      <NamedColors label="Theme colors" colors={THEME_COLORS.map((c) => ({ ...c, hex: theme.colors[c.key] }))} onChange={(slot, hex) => engine.run({ cmd: 'themeColor', index, slot, hex })} />
      {font('heading', 'Headings')}
      {font('body', 'Body')}
    </Section>
  )
})

/** PowerPoint's patterns, in its order and by its names. */
const PATTERNS = Object.entries({
  pct5: '5%', pct10: '10%', pct20: '20%', pct25: '25%', pct30: '30%', pct40: '40%', pct50: '50%', pct60: '60%', pct70: '70%', pct75: '75%', pct80: '80%', pct90: '90%',
  ltDnDiag: 'Light downward diagonal', ltUpDiag: 'Light upward diagonal', dkDnDiag: 'Dark downward diagonal', dkUpDiag: 'Dark upward diagonal', wdDnDiag: 'Wide downward diagonal', wdUpDiag: 'Wide upward diagonal',
  ltVert: 'Light vertical', ltHorz: 'Light horizontal', narVert: 'Narrow vertical', narHorz: 'Narrow horizontal', dkVert: 'Dark vertical', dkHorz: 'Dark horizontal',
  dashDnDiag: 'Dashed downward diagonal', dashUpDiag: 'Dashed upward diagonal', dashHorz: 'Dashed horizontal', dashVert: 'Dashed vertical',
  smConfetti: 'Small confetti', lgConfetti: 'Large confetti', zigZag: 'Zigzag', wave: 'Wave', diagBrick: 'Diagonal brick', horzBrick: 'Horizontal brick', weave: 'Weave', plaid: 'Plaid', divot: 'Divot',
  dotGrid: 'Dotted grid', dotDmnd: 'Dotted diamond', shingle: 'Shingle', trellis: 'Trellis', sphere: 'Sphere', smGrid: 'Small grid', lgGrid: 'Large grid', smCheck: 'Small checkerboard', lgCheck: 'Large checkerboard', openDmnd: 'Outlined diamond', solidDmnd: 'Solid diamond',
}).map(([value, label]) => ({ value, label }))

const BACKGROUNDS = [
  { value: 'color', label: 'Color' },
  { value: 'gradient', label: 'Gradient' },
  { value: 'pattern', label: 'Pattern' },
  { value: 'picture', label: 'Picture' },
]

/** What's behind everything, and a way back to what it would have. */
function BackgroundFields({ engine, indexes, fixed }: { engine: SlidesEngine; indexes: number[]; fixed?: boolean }) {
  const { own, color, fill: now, master } = engine.background(indexes[0])
  // A picture was asked for, and isn't chosen yet: a web page may open its file chooser only on a click.
  const [choosing, setChoosing] = useState(false)
  const set = (fill: Background | null) => {
    setChoosing(false)
    engine.run({ cmd: 'background', indexes, fill })
  }
  const fill: Background | null = choosing ? { kind: 'picture', media: '' } : now
  // The color to go on with as another kind.
  const shown = (now?.kind === 'gradient' ? now.from : now?.kind === 'pattern' ? now.back : color) ?? '#FFFFFF'
  const pick = async () => {
    const [file] = await pickImages({ multiple: false })
    if (!file) return
    const { bytes, type } = await loadImage(file, engine)
    setChoosing(false)
    engine.backgroundPicture(indexes, bytes, type)
  }
  const change = (kind: string) => {
    if (kind === 'color') set({ kind, hex: shown })
    else if (kind === 'gradient') set({ kind, from: shown, to: engine.themeAt(indexes[0]).colors.accent1, angle: 90 })
    else if (kind === 'pattern') set({ kind, preset: 'pct20', fore: engine.themeAt(indexes[0]).colors.accent1, back: shown })
    else {
      setChoosing(true)
      void pick()
    }
  }
  return (
    <>
      <div className="docx-color-row">
        <SelectField label="Background" value={fill?.kind ?? null} placeholder="Theme" options={BACKGROUNDS} onChange={change} />
        {!fixed && (
          <Button disabled={!own} title="Use the background it would have" onClick={() => set(null)}>
            Reset
          </Button>
        )}
      </div>
      {(!fill || fill.kind === 'color') && <ColorField value={color} label="Background color" onChange={(hex) => set({ kind: 'color', hex: `#${hex}` })} />}
      {fill?.kind === 'gradient' && (
        <>
          <div className="grid-2">
            <ColorField value={fill.from} label="From" onChange={(hex) => set({ ...fill, from: `#${hex}` })} />
            <ColorField value={fill.to} label="To" onChange={(hex) => set({ ...fill, to: `#${hex}` })} />
          </div>
          <NumberField label="∠" value={Math.round(fill.angle)} suffix="°" onCommit={(angle) => set({ ...fill, angle })} />
        </>
      )}
      {fill?.kind === 'pattern' && (
        <>
          <SelectField value={fill.preset} options={PATTERNS} onChange={(preset) => set({ ...fill, preset })} />
          <div className="grid-2">
            <ColorField value={fill.fore} label="Lines" onChange={(hex) => set({ ...fill, fore: `#${hex}` })} />
            <ColorField value={fill.back} label="Behind them" onChange={(hex) => set({ ...fill, back: `#${hex}` })} />
          </div>
        </>
      )}
      {fill?.kind === 'picture' && (
        <ActGrid columns={1}>
          <Act icon={<ImageIcon size={15} />} label="Choose picture" onClick={() => void pick()} />
        </ActGrid>
      )}
      {!fixed && <BlockRow end={<Switch label="Master’s shapes" checked={master} onChange={(show) => engine.run({ cmd: 'masterShapes', indexes, show })} />}>Master’s shapes</BlockRow>}
    </>
  )
}

/** The layout or master being edited. */
function LayoutSection({ engine, design }: { engine: SlidesEngine; design: DesignInfo }) {
  const { index, master, name, slides } = design
  const { at, count } = placeOfLayout(engine, index)
  return (
    <Section title={master ? 'Master' : 'Layout'} actions={<span className="block-count">{slides === 1 ? '1 slide' : `${slides} slides`}</span>}>
      <TextEntry label={master ? 'Master name' : 'Layout name'} value={name} commit={(name) => name && engine.run({ cmd: 'renameDesign', index, name })} />
      {master ? (
        <Tools>
          <IconButton label="Duplicate" onClick={() => engine.run({ cmd: 'copyMaster', index })}>
            <Copy size={15} />
          </IconButton>
          <IconButton label="Move up" disabled={placeOfMaster(engine, index) === 0} onClick={() => engine.run({ cmd: 'moveMaster', index, to: placeOfMaster(engine, index) - 1 })}>
            <ArrowUpToLine size={15} />
          </IconButton>
          <IconButton label="Move down" disabled={placeOfMaster(engine, index) >= masterCount(engine) - 1} onClick={() => engine.run({ cmd: 'moveMaster', index, to: placeOfMaster(engine, index) + 1 })}>
            <ArrowDownToLine size={15} />
          </IconButton>
          <IconButton label={slides ? 'Slides use this master' : 'Delete'} disabled={slides > 0 || masterCount(engine) < 2} onClick={() => engine.run({ cmd: 'deleteMaster', index })}>
            <Trash2 size={15} />
          </IconButton>
        </Tools>
      ) : (
        <Tools>
          <IconButton label="Duplicate" onClick={() => engine.run({ cmd: 'addLayout', index, copy: true })}>
            <Copy size={15} />
          </IconButton>
          <IconButton label="Move up" disabled={at === 0} onClick={() => engine.run({ cmd: 'moveLayout', index, to: at - 1 })}>
            <ArrowUpToLine size={15} />
          </IconButton>
          <IconButton label="Move down" disabled={at >= count - 1} onClick={() => engine.run({ cmd: 'moveLayout', index, to: at + 1 })}>
            <ArrowDownToLine size={15} />
          </IconButton>
          <IconButton label={slides ? 'Slides use this layout' : 'Delete'} disabled={slides > 0 || count < 2} onClick={() => engine.run({ cmd: 'deleteLayout', index })}>
            <Trash2 size={15} />
          </IconButton>
        </Tools>
      )}
      <BackgroundFields key={index} engine={engine} indexes={[index]} fixed={master} />
      <ActGrid columns={1}>
        <Act icon={<Plus size={15} />} label="New layout" onClick={() => engine.run({ cmd: 'addLayout', index, copy: false })} />
        {master && <Act icon={<Plus size={15} />} label="New master" onClick={() => addMaster(engine)} />}
      </ActGrid>
    </Section>
  )
}

const PLACEHOLDERS = [
  { kind: 'title', label: 'Title' },
  { kind: 'body', label: 'Text' },
  { kind: 'obj', label: 'Content' },
  { kind: 'pic', label: 'Picture' },
  { kind: 'tbl', label: 'Table' },
  { kind: 'chart', label: 'Chart' },
]

const DesignSection = memo(function DesignSection({ engine, tabId, onEditLayouts }: { engine: SlidesEngine; tabId: string; onEditLayouts: (() => void) | null }) {
  const [themeMenu, setThemeMenu] = useState<{ x: number; y: number; opener: HTMLButtonElement } | null>(null)
  const [themeError, setThemeError] = useState(false)
  const shared = useCollab((s) => Boolean(s[tabId]))
  return (
    <Section title="Design">
      <ActGrid columns={1}>
        <Act
          icon={<Palette size={15} />}
          label="Theme"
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
        {onEditLayouts && <Act icon={<LayoutTemplate size={15} />} label="Edit layouts" onClick={onEditLayouts} />}
      </ActGrid>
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

const LinkedExcelInspectorSection = memo(function LinkedExcelInspectorSection({
  excelLinks,
  activeTag,
  onOpenExcelModal,
  onOpenExcelSource,
}: {
  excelLinks: ExcelLinksController
  activeTag?: string
  onOpenExcelModal: () => void
  onOpenExcelSource: (link: ExcelLink) => void
}) {
  return (
    <Section title="Linked Excel" collapsible defaultOpen={excelLinks.links.length > 0 || !!activeTag}>
      <LinkedExcelSection
        controller={excelLinks}
        activeTag={activeTag}
        onOpenInsert={onOpenExcelModal}
        onOpenSource={onOpenExcelSource}
      />
    </Section>
  )
})

const PresentSection = memo(function PresentSection({ hasSlides, onPresent }: { hasSlides: boolean; onPresent: (from: 'start' | 'slide' | 'presenter') => void }) {
  return (
    <Section title="Present">
      <ActGrid columns={1}>
        <Act icon={<Play size={15} />} label="Play from this slide" title={withKeys('Play from this slide', 'pptx.present')} disabled={!hasSlides} onClick={() => onPresent('slide')} />
        <Act icon={<Play size={15} />} label="Play from start" title={withKeys('Play from start', 'pptx.present-start')} disabled={!hasSlides} onClick={() => onPresent('start')} />
        <Act icon={<MonitorPlay size={15} />} label="Presenter view" title={withKeys('Presenter view', 'pptx.presenter')} disabled={!hasSlides} onClick={() => onPresent('presenter')} />
      </ActGrid>
    </Section>
  )
})

/** Looks offered for tables: the deck's own accent first, when it has one. */
export function tableLooks(deck: Deck): TableLook[] {
  const theme = themeLook(deck.engine.theme.colors.accent1)
  return theme ? [theme, ...TABLE_LOOKS] : TABLE_LOOKS
}

function TableSection({ deck, el }: { deck: Deck; el: Element }) {
  const { engine } = deck
  const data = el.table
  const looks = tableLooks(deck)
  if (!data) return null
  const look = looks.find((l) => l.style === data.style)
  const header = data.header
  const banded = data.banded
  const first = data.textStyle
  const fonts = Array.from(new Set([engine.theme.body, engine.theme.heading, ...FONTS].filter(Boolean)))
  const op = (op: string, value?: string | number) => engine.run({ cmd: 'table', op, value: value == null ? null : String(value) })
  const style = (patch: TextStyle) => engine.run({ cmd: 'tableTextStyle', patch })

  return (
    <Section title="Table" actions={<span className="block-count">{`${data.rows} × ${data.columns}`}</span>}>
      <div className="table-looks">
        {looks.map((l) => (
          <button
            key={l.id}
            type="button"
            title={l.label}
            aria-label={`${l.label} table style`}
            className={`table-look ${look?.id === l.id ? 'on' : ''}`}
            onClick={() => op('style', l.style)}
          >
            <span style={{ background: l.header, borderBottom: l.open ? `1.5px solid ${l.text}` : undefined }} />
            <span style={{ background: l.band, boxShadow: `inset 0 -1px ${l.line}` }} />
            <span style={{ background: l.body, boxShadow: `inset 0 -1px ${l.line}` }} />
            <span style={{ background: l.band }} />
          </button>
        ))}
      </div>
      <div className="grid-2">
        <Button className={header ? 'active-chip' : ''} onClick={() => op('header')}>
          Header row
        </Button>
        <Button className={banded ? 'active-chip' : ''} onClick={() => op('banded')}>
          Banded rows
        </Button>
      </div>
      <div className="grid-2">
        <Stepper label="Rows" value={data.rows} min={1} max={50} onChange={(n) => op('rows', n)} />
        <Stepper label="Columns" value={data.columns} min={1} max={20} onChange={(n) => op('cols', n)} />
      </div>
      <div className="ed-font-row">
        <SelectField value={first?.fontFamily ?? null} placeholder="Theme font" options={fonts.map((f) => ({ value: f, label: f }))} onChange={(f) => style({ fontFamily: f })} />
        <NumberField label={<span className="sr-label">Font size</span>} value={first?.fontSize ?? null} precision={1} min={4} max={200} onCommit={(v) => style({ fontSize: v })} />
      </div>
      <Segmented
        value={first?.align === 'center' || first?.align === 'right' ? first.align : 'left'}
        onChange={(a) => style({ align: a })}
        options={[
          { value: 'left', icon: <AlignLeft size={15} />, title: 'Align left' },
          { value: 'center', icon: <AlignCenter size={15} />, title: 'Center' },
          { value: 'right', icon: <AlignRight size={15} />, title: 'Align right' },
        ]}
      />
    </Section>
  )
}

function Stepper({ label, value, min, max, onChange }: { label: string; value: number; min: number; max: number; onChange: (n: number) => void }) {
  return (
    <div className="stepper">
      <span className="field-label">{label}</span>
      <IconButton label={`Fewer ${label.toLowerCase()}`} size="sm" disabled={value <= min} onClick={() => onChange(value - 1)}>
        <Minus size={13} />
      </IconButton>
      <span className="stepper-value">{value}</span>
      <IconButton label={`More ${label.toLowerCase()}`} size="sm" disabled={value >= max} onClick={() => onChange(value + 1)}>
        <Plus size={13} />
      </IconButton>
    </div>
  )
}

const TextSection = memo(
  function TextSection({ engine, textStyle, themeBody, themeHeading }: { engine: SlidesEngine; textStyle?: TextStyle; themeBody?: string; themeHeading?: string }) {
    const style: TextStyle = textStyle ?? {}
    const set = (patch: TextStyle) => engine.run({ cmd: 'textStyle', patch })
    const fonts = Array.from(new Set([themeBody, themeHeading, ...FONTS].filter(Boolean) as string[]))
    const align = style.align === 'center' || style.align === 'right' || style.align === 'justify' ? style.align : 'left'
    return (
      <Section title="Text">
        <div className="ed-font-row">
          <SelectField value={style.fontFamily ?? null} placeholder="Theme font" options={fonts.map((f) => ({ value: f, label: f }))} onChange={(f) => set({ fontFamily: f })} />
          <NumberField label={<span className="sr-label">Font size</span>} value={style.fontSize ?? null} precision={1} min={1} max={400} onCommit={(v) => set({ fontSize: v })} />
        </div>
        <div className="block-tools">
          <FormatPainter engine={engine} />
          <IconButton label={withKeys('Bold', 'text.bold')} active={!!style.bold} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ bold: !style.bold })}>
            <Bold size={15} />
          </IconButton>
          <IconButton label={withKeys('Italic', 'text.italic')} active={!!style.italic} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ italic: !style.italic })}>
            <Italic size={15} />
          </IconButton>
          <IconButton label={withKeys('Underline', 'text.underline')} active={!!style.underline} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ underline: !style.underline })}>
            <Underline size={15} />
          </IconButton>
          <IconButton label="Strikethrough" active={!!style.strikethrough} onMouseDown={(e) => e.preventDefault()} onClick={() => set({ strikethrough: !style.strikethrough })}>
            <Strikethrough size={15} />
          </IconButton>
          <IconButton label="Bulleted list" onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'bullets', kind: 'bullet' })}>
            <List size={15} />
          </IconButton>
          <IconButton label="Numbered list" onMouseDown={(e) => e.preventDefault()} onClick={() => engine.run({ cmd: 'bullets', kind: 'numbered' })}>
            <ListOrdered size={15} />
          </IconButton>
        </div>
        <Segmented
          value={align}
          onChange={(a) => set({ align: a })}
          options={[
            { value: 'left', icon: <AlignLeft size={15} />, title: 'Align left' },
            { value: 'center', icon: <AlignCenter size={15} />, title: 'Center' },
            { value: 'right', icon: <AlignRight size={15} />, title: 'Align right' },
            { value: 'justify', icon: <AlignJustify size={15} />, title: 'Justify' },
          ]}
        />
        <ColorField value={normalizeHex(style.color)} label="Text color" onChange={(hex) => set({ color: `#${hex}` })} />
        <Swatches value={normalizeHex(style.color)} onPick={(hex) => set({ color: `#${hex}` })} />
      </Section>
    )
  },
  (a, b) => a.engine === b.engine && a.themeBody === b.themeBody && a.themeHeading === b.themeHeading && selectorEqual(a.textStyle, b.textStyle),
)

const FillSection = memo(
  function FillSection({ engine, shapeStyle }: { engine: SlidesEngine; shapeStyle?: ShapeStyle }) {
    const s: ShapeStyle = shapeStyle ?? {}
    const noFill = s.fillMode === 'none' || (!s.fillColor && s.fillMode !== 'solid')
    return (
      <Section title="Fill & line">
        <div className="docx-color-row">
          <ColorField value={noFill ? null : normalizeHex(s.fillColor)} label="No fill" onChange={(hex) => engine.run({ cmd: 'fill', hex })} />
          <Button className={noFill ? 'active-chip' : ''} onClick={() => engine.run({ cmd: 'fill', hex: null })}>
            None
          </Button>
        </div>
        <Swatches value={noFill ? null : normalizeHex(s.fillColor)} onPick={(hex) => engine.run({ cmd: 'fill', hex })} />
        <div className="grid-2">
          <ColorField value={normalizeHex(s.strokeColor)} label="No line" onChange={(hex) => engine.run({ cmd: 'line', hex, width: s.strokeWidth || 1 })} />
          <NumberField label="W" suffix="pt" value={s.strokeWidth ?? 0} min={0} max={50} step={0.5} precision={1} onCommit={(w) => engine.run({ cmd: 'line', hex: null, width: w })} />
        </div>
      </Section>
    )
  },
  (a, b) => a.engine === b.engine && selectorEqual(a.shapeStyle, b.shapeStyle),
)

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
  const kind = el.type === 'text' ? 'Text box' : el.type === 'image' ? 'Image' : el.type[0].toUpperCase() + el.type.slice(1)
  return (
    <Section title={el.type === 'chart' ? 'Position and size' : kind}>
      <div className="grid-2">
        <NumberField label="X" value={el.x} onCommit={(x) => update({ x })} />
        <NumberField label="Y" value={el.y} onCommit={(y) => update({ y })} />
        <NumberField label="W" value={el.width} min={1} onCommit={(width) => update(picture ? { width, height: Math.max(1, (el.height * width) / el.width) } : { width })} />
        <NumberField label="H" value={el.height} min={1} onCommit={(height) => update(picture ? { height, width: Math.max(1, (el.width * height) / el.height) } : { height })} />
        <NumberField label="∠" value={el.rotation ?? 0} suffix="°" onCommit={(r) => update({ rotation: ((r % 360) + 360) % 360 })} />
        <div className="block-tools">
          {(el.type === 'image' || el.type === 'connector' || el.type === 'table') && <FormatPainter engine={engine} />}
          <IconButton label="Flip horizontally" onClick={() => engine.run({ cmd: 'flip', horizontal: true })}>
            <FlipHorizontal2 size={15} />
          </IconButton>
          <IconButton label="Flip vertically" onClick={() => engine.run({ cmd: 'flip', horizontal: false })}>
            <FlipVertical2 size={15} />
          </IconButton>
        </div>
      </div>
      <AlignButtons engine={engine} toSlide />
      <LayerButtons onArrange={onArrange} canArrange={canArrange} />
      <ActGrid>
        {el.type === 'image' && <Act icon={<Crop size={15} />} label="Crop" disabled={!onCrop} title={onCrop ? 'Crop' : 'A rotated or flipped picture can’t be cropped here'} onClick={() => onCrop?.()} />}
        {el.type === 'image' && el.media && !el.linkTag && !el.mathTag && <Act icon={<Pencil size={15} />} label="Edit" title="Edit in the Images editor" onClick={() => onEdit(el.id)} />}
        {!el.mathTag && ['shape', 'text', 'connector', 'image'].includes(el.type) && <ChangeShape engine={engine} line={el.type === 'connector'} picture={el.type === 'image'} />}
        {el.type === 'group' && <Act icon={<Ungroup size={15} />} label="Ungroup" onClick={() => engine.run({ cmd: 'ungroup' })} title={withKeys('Ungroup', 'pptx.ungroup')} />}
        <Act icon={<Copy size={15} />} label="Duplicate" onClick={() => engine.run({ cmd: 'duplicate' })} title={withKeys('Duplicate', 'pptx.duplicate')} />
        <Act icon={<Trash2 size={15} />} label="Delete" onClick={() => engine.run({ cmd: 'delete' })} />
      </ActGrid>
    </Section>
  )
}

const ALIGN: { how: string; label: string; icon: ReactNode }[] = [
  { how: 'left', label: 'Align left', icon: <AlignStartVertical size={15} /> },
  { how: 'center', label: 'Align centers', icon: <AlignCenterVertical size={15} /> },
  { how: 'right', label: 'Align right', icon: <AlignEndVertical size={15} /> },
  { how: 'top', label: 'Align top', icon: <AlignStartHorizontal size={15} /> },
  { how: 'middle', label: 'Align middles', icon: <AlignCenterHorizontal size={15} /> },
  { how: 'bottom', label: 'Align bottom', icon: <AlignEndHorizontal size={15} /> },
]
const ALIGN_TO_SLIDE: Record<string, string> = {
  left: 'Align to the slide’s left',
  center: 'Center across the slide',
  right: 'Align to the slide’s right',
  top: 'Align to the slide’s top',
  middle: 'Center down the slide',
  bottom: 'Align to the slide’s bottom',
}

/** Lines the selected objects up with each other, or with the slide. */
function AlignButtons({ engine, toSlide }: { engine: SlidesEngine; toSlide: boolean }) {
  return (
    <div className="block-tools">
      {ALIGN.map(({ how, label, icon }) => (
        <IconButton key={how} label={toSlide ? ALIGN_TO_SLIDE[how] : label} onClick={() => engine.run({ cmd: 'align', how, toSlide })}>
          {icon}
        </IconButton>
      ))}
    </div>
  )
}

/** Stacking order for the selected objects, as PowerPoint's Arrange menu. */
function LayerButtons({ onArrange, canArrange }: { onArrange: (how: Restack) => void; canArrange: (how: Restack) => boolean }) {
  const layer = (how: Restack, short: string, label: string, icon: ReactNode) => (
    <Act icon={icon} label={short} disabled={!canArrange(how)} title={withKeys(label, `pptx.${how}`)} aria-label={label} onClick={() => onArrange(how)} />
  )
  return (
    <>
      <ActGrid>
        {layer('front', 'To front', 'Bring to front', <BringToFront size={15} />)}
        {layer('back', 'To back', 'Send to back', <SendToBack size={15} />)}
        {layer('forward', 'Forward', 'Bring forward', <MoveUp size={15} />)}
        {layer('backward', 'Backward', 'Send backward', <MoveDown size={15} />)}
      </ActGrid>
    </>
  )
}

const LinkSection = memo(function LinkSection({ engine, elId, url, onPlayVideo }: { engine: SlidesEngine; elId: string; url?: string; onPlayVideo: (id: string) => void }) {
  const video = url ? parseVideoLink(url) : null
  return (
    <Section title="Link" collapsible defaultOpen={!!url}>
      {video && video.provider !== 'other' && (
        <Button onClick={() => onPlayVideo(elId)}>
          <Play size={14} /> Play video
        </Button>
      )}
      <UrlField
        key={elId}
        initial={url ?? ''}
        placeholder="https://"
        submitLabel={url ? 'Update' : 'Add link'}
        onSubmit={(value) => {
          const href = /^[a-z]+:/i.test(value) ? value : `https://${value}`
          engine.run({ cmd: 'link', id: Number(elId), url: href })
        }}
        onClear={() => engine.run({ cmd: 'link', id: Number(elId), url: null })}
      />
    </Section>
  )
})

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
      <LayerButtons onArrange={onArrange} canArrange={canArrange} />
      {pickedShapes(deck.elements, new Set(deck.selectedIds)).some((el) => el.type !== 'connector') && (
        <ActGrid>
          <ChangeShape engine={engine} />
        </ActGrid>
      )}
    </Section>
  )
}

/** Text styling for every selected object that holds text, all at once (one undo step). */
function GroupTextSection({ deck }: { deck: Deck }) {
  const { engine, elements, selectedIds } = deck
  const ids = new Set(selectedIds)
  const texts = pickedText(elements, ids)
  if (!texts.length) return null
  // Show a value only when every box agrees on it.
  const shared = <K extends keyof TextStyle>(key: K) => {
    const first = texts[0].textStyle?.[key]
    return texts.every((t) => t.textStyle?.[key] === first) ? first : undefined
  }
  const set = (patch: TextStyle) => engine.run({ cmd: 'textStyle', patch })
  const fonts = Array.from(new Set([engine.theme.body, engine.theme.heading, ...FONTS].filter(Boolean) as string[]))
  const all = (key: 'bold' | 'italic' | 'underline' | 'strikethrough') => texts.every((t) => !!t.textStyle?.[key])
  const color = normalizeHex(shared('color') as string | undefined)
  const align = shared('align')
  return (
    <Section title="Text" actions={texts.length > 1 ? <Count n={texts.length} /> : undefined}>
      <div className="ed-font-row">
        <SelectField value={(shared('fontFamily') as string | undefined) ?? null} placeholder="Mixed fonts" options={fonts.map((f) => ({ value: f, label: f }))} onChange={(f) => set({ fontFamily: f })} />
        <NumberField label={<span className="sr-label">Font size</span>} value={(shared('fontSize') as number | undefined) ?? null} precision={1} min={1} max={400} onCommit={(v) => set({ fontSize: v })} />
      </div>
      <div className="block-tools">
        <FormatPainter engine={engine} />
        <IconButton label={withKeys('Bold', 'text.bold')} active={all('bold')} onClick={() => set({ bold: !all('bold') })}>
          <Bold size={15} />
        </IconButton>
        <IconButton label={withKeys('Italic', 'text.italic')} active={all('italic')} onClick={() => set({ italic: !all('italic') })}>
          <Italic size={15} />
        </IconButton>
        <IconButton label={withKeys('Underline', 'text.underline')} active={all('underline')} onClick={() => set({ underline: !all('underline') })}>
          <Underline size={15} />
        </IconButton>
        <IconButton label="Strikethrough" active={all('strikethrough')} onClick={() => set({ strikethrough: !all('strikethrough') })}>
          <Strikethrough size={15} />
        </IconButton>
      </div>
      <Segmented
        value={align === 'center' || align === 'right' || align === 'justify' || align === 'left' ? align : null}
        onChange={(a) => set({ align: a })}
        options={[
          { value: 'left', icon: <AlignLeft size={15} />, title: 'Align left' },
          { value: 'center', icon: <AlignCenter size={15} />, title: 'Center' },
          { value: 'right', icon: <AlignRight size={15} />, title: 'Align right' },
          { value: 'justify', icon: <AlignJustify size={15} />, title: 'Justify' },
        ]}
      />
      <ColorField value={color} label="Text color" onChange={(hex) => set({ color: `#${hex}` })} />
      <Swatches value={color} onPick={(hex) => set({ color: `#${hex}` })} />
    </Section>
  )
}

function GroupFillSection({ deck }: { deck: Deck }) {
  const { engine, elements, selectedIds } = deck
  const ids = new Set(selectedIds)
  const shapes = pickedShapes(elements, ids)
  if (!shapes.length) return null
  const set = (patch: ShapeStyle) => engine.run({ cmd: 'fill', hex: patch.fillMode === 'none' ? null : patch.fillColor })
  const fills = shapes.map((e) => e.shapeStyle)
  const first = normalizeHex(fills[0]?.fillMode === 'none' ? undefined : fills[0]?.fillColor)
  const value = fills.every((f) => normalizeHex(f?.fillMode === 'none' ? undefined : f?.fillColor) === first) ? first : null
  return (
    <Section title="Fill">
      <div className="docx-color-row">
        <ColorField value={value} label="Fill" onChange={(hex) => set({ fillMode: 'solid', fillColor: `#${hex}` })} />
        <Button onClick={() => set({ fillMode: 'none' })}>None</Button>
      </div>
      <Swatches value={value} onPick={(hex) => set({ fillMode: 'solid', fillColor: `#${hex}` })} />
    </Section>
  )
}

/** The slide number, date and footer on the picked slides. */
function FooterSection({ deck, indexes }: { deck: Deck; indexes: readonly number[] }) {
  const { engine, slides } = deck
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
  return (
    <Section title="Footers">
      <BlockRow end={<Switch label="Slide number" checked={numbered} onChange={(number) => show({ number })} />}>Slide number</BlockRow>
      {numbered && <NumberField label="First slide" value={engine.firstNumber} min={0} max={9999} onCommit={(number) => engine.run({ cmd: 'firstNumber', number: Math.round(number) })} />}
      <BlockRow end={<Switch label="Date" checked={dated} onChange={(on) => show({ date: on ? today('datetime1') : null })} />}>Date</BlockRow>
      {dated && date && (
        <SelectField
          value={format}
          options={[...DATE_FIELDS.map((f) => ({ value: f, label: dateField(f, lang) ?? f })), { value: 'fixed', label: 'Fixed date' }]}
          onChange={(f) => show({ date: f === 'fixed' ? { format: null, text: dateField(format, lang) ?? date.text } : today(f) })}
        />
      )}
      {dated && date && format === 'fixed' && <TextEntry label="Date text" value={date.text} commit={(text) => show({ date: { format: null, text } })} />}
      <TextEntry label="Footer text" caption="Footer" value={picked.every((s) => s.footers.footer === footer) ? (footer ?? '') : ''} commit={(text) => show({ footer: text || null })} />
      <BlockRow end={<Switch label="On title slides" checked={engine.footersOnTitles} onChange={(on) => engine.run({ cmd: 'footersOnTitles', on })} />}>On title slides</BlockRow>
      <ActGrid columns={1}>
        <Act
          icon={<Copy size={15} />}
          label="Use on every slide"
          disabled={slides.length < 2}
          onClick={() => show(first.footers, slides.flatMap((s, i) => (s.title && !engine.footersOnTitles ? [] : [i])))}
        />
      </ActGrid>
    </Section>
  )
}

const EMU_PER_PIXEL = 9525
const PIXELS_PER_INCH = 96
/** PowerPoint's sizes, in pixels, the long side first. */
const SLIDE_SIZES = [
  { value: 'wide', label: 'Widescreen (16:9)', long: 1280, short: 720 },
  { value: 'standard', label: 'Standard (4:3)', long: 960, short: 720 },
  { value: 'screen16x9', label: 'On-screen (16:9)', long: 960, short: 540 },
  { value: 'screen16x10', label: 'On-screen (16:10)', long: 960, short: 600 },
  { value: 'a4', label: 'A4', long: 1040, short: 720 },
  { value: 'a3', label: 'A3', long: 1344, short: 1008 },
]
const nearly = (a: number, b: number) => Math.abs(a - b) < 0.5

/** Changes the slides' size, after asking what to do with what's on them when it could go either way. */
async function resizeSlides(engine: SlidesEngine, width: number, height: number) {
  const [x, y] = [width / engine.width, height / engine.height]
  let fill = false
  if ((x < 1 || y < 1) && Math.abs(x - y) > 0.001) {
    const { showDialog } = await import('../../lib/dialogs')
    const answer = await showDialog({
      kind: 'info',
      title: 'Scale what’s on the slides?',
      message: 'Fit makes it smaller, so all of it stays on the slide. Fill keeps it larger, and some may run past the edges.',
      buttons: [
        { label: 'Cancel', value: 'cancel' },
        { label: 'Fill', value: 'fill' },
        { label: 'Fit', value: 'fit', primary: true },
      ],
      cancelValue: 'cancel',
    })
    if (answer === 'cancel' || engine.disposed) return
    fill = answer === 'fill'
  }
  engine.run({ cmd: 'slideSize', width: Math.round(width * EMU_PER_PIXEL), height: Math.round(height * EMU_PER_PIXEL), fill })
}

const SizeSection = memo(function SizeSection({ engine, width, height }: { engine: SlidesEngine; width: number; height: number }) {
  // A size being typed, until it's used: both sides change the slides at once.
  const [draft, setDraft] = useState<{ width: number; height: number } | null>(null)
  useEffect(() => setDraft(null), [width, height])
  const [long, short] = [Math.max(width, height), Math.min(width, height)]
  const inches = (v: number) => v / PIXELS_PER_INCH
  const shown = (v: number) => String(Number(inches(v).toFixed(2)))
  const portrait = height > width
  const turned = (l: number, s: number, up: boolean) => void resizeSlides(engine, up ? s : l, up ? l : s)
  return (
    <Section title="Slide size" collapsible defaultOpen={false} actions={<span className="block-count">{`${shown(width)} × ${shown(height)} in`}</span>}>
      <SelectField
        value={SLIDE_SIZES.find((s) => nearly(s.long, long) && nearly(s.short, short))?.value ?? null}
        placeholder="Custom"
        options={SLIDE_SIZES}
        onChange={(v) => {
          const size = SLIDE_SIZES.find((s) => s.value === v)
          if (size) turned(size.long, size.short, portrait)
        }}
      />
      <Segmented
        value={portrait ? 'portrait' : 'landscape'}
        onChange={(o) => (o === 'portrait') !== portrait && turned(long, short, o === 'portrait')}
        options={[
          { value: 'portrait', label: 'Portrait' },
          { value: 'landscape', label: 'Landscape' },
        ]}
      />
      <div className="grid-2">
        <NumberField label="W" suffix="in" value={inches(draft?.width ?? width)} precision={2} step={0.25} min={1} max={56} onCommit={(v) => setDraft({ height, ...draft, width: v * PIXELS_PER_INCH })} />
        <NumberField label="H" suffix="in" value={inches(draft?.height ?? height)} precision={2} step={0.25} min={1} max={56} onCommit={(v) => setDraft({ width, ...draft, height: v * PIXELS_PER_INCH })} />
      </div>
      {draft && (
        <Button variant="primary" onClick={() => void resizeSlides(engine, draft.width, draft.height)}>
          Resize slides
        </Button>
      )}
    </Section>
  )
})

/** Transition into the picked slides, with a preview played from the slide before. */
function TransitionSection({ deck, indexes }: { deck: Deck; indexes: readonly number[] }) {
  const { engine, slides } = deck
  const [run, setRun] = useState(0)
  const first = slides[indexes[0]]
  if (!first) return null
  const current = first.transition
  const type = indexes.every((i) => (slides[i]?.transition?.kind || 'none') === (current?.kind || 'none')) ? (current?.kind || 'none') : null
  const option = TRANSITIONS.find((t) => t.value === type)
  const set = (change: (t: Transition | undefined) => Transition | undefined, targets: readonly number[] = indexes) => {
    const firstNext = change(slides[targets[0]]?.transition) ?? null
    const uniform = targets.every((i) => {
      const next = change(slides[i]?.transition) ?? null
      return JSON.stringify(next) === JSON.stringify(firstNext)
    })
    if (uniform) {
      engine.run({ cmd: 'transition', indexes: [...targets], transition: firstNext })
    } else {
      engine.run({ cmd: 'beginGroup' })
      try {
        for (const index of targets) engine.run({ cmd: 'transition', indexes: [index], transition: change(slides[index]?.transition) ?? null })
      } finally {
        engine.run({ cmd: 'endGroup' })
      }
    }
    setRun((r) => r + 1)
  }
  const options = TRANSITIONS.map((t) => ({ value: t.value as string, label: t.label }))
  if (type && !option) options.push({ value: type, label: type })
  const before = slides[indexes[0] - 1]
  const width = 244
  const playing = type && type !== 'none' && type !== 'cut'
  return (
    <Section title="Transition">
      <SelectField value={type} placeholder="Mixed" options={options} onChange={(v) => set((t) => changeTransition(t, v as Transition['kind']))} />
      {playing && (
        <>
          <div className="grid-2">
            {option?.directions ? (
              <SelectField value={current?.direction ?? 'l'} options={DIRECTIONS} onChange={(d) => set((t) => t && { ...t, direction: d })} />
            ) : (
              <span />
            )}
            <NumberField
              label={<span className="sr-label">Duration</span>}
              suffix="s"
              value={(current?.durationMs ?? 700) / 1000}
              precision={2}
              step={0.1}
              min={0.1}
              max={10}
              onCommit={(v) => set((t) => t && { ...t, durationMs: Math.round(v * 1000) })}
            />
          </div>
          <button type="button" className="transition-preview" style={{ height: (width * engine.height) / engine.width }} title="Play the transition" onClick={() => setRun((r) => r + 1)}>
            <SlideSwap
              run={run}
              transition={current}
              outgoing={before ? <SlideImage engine={engine} index={indexes[0] - 1} revision={before.revision} width={width} lazy={false} /> : <div className="transition-blank" />}
              incoming={<SlideImage engine={engine} index={indexes[0]} revision={first.revision} width={width} lazy={false} />}
            />
          </button>
        </>
      )}
      <ActGrid columns={1}>
        <Act icon={<Copy size={15} />} label="Use on every slide" disabled={slides.length < 2} onClick={() => set(() => current, slides.map((_, i) => i))} />
      </ActGrid>
    </Section>
  )
}

function Swatches({ value, onPick }: { value: string | null; onPick: (hex: string) => void }) {
  return (
    <div className="color-dots" role="group" aria-label="Colors">
      {SWATCHES.map((c) => (
        <button
          key={c}
          type="button"
          aria-label={`#${c}`}
          className={`color-dot ${value === c ? 'on' : ''}`}
          style={{ background: `#${c}` }}
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => onPick(c)}
        />
      ))}
    </div>
  )
}

const LEGENDS = [
  { value: 'none', label: 'None' },
  { value: 'bottom', label: 'Bottom' },
  { value: 'right', label: 'Right' },
  { value: 'top', label: 'Top' },
  { value: 'left', label: 'Left' },
]

function ChartSection({ engine, id, chart }: { engine: SlidesEngine; id: number; chart: ChartInfo }) {
  const [selected, setSelected] = useState(0)
  const series = Math.min(selected, chart.series.length - 1)
  const current = chart.series[series]
  const [page, setPage] = useState(0)
  const size = 50
  const pages = Math.ceil(current.values.length / size)
  const start = Math.max(0, Math.min(page, pages - 1)) * size
  const edit = (field: string, value: string, point = 0) => engine.run({ cmd: 'editChart', id, edit: { series, field, value, point } })
  const setTable = (change: (table: ChartTable) => ChartTable) => engine.run({ cmd: 'editChart', id, edit: { field: 'table', value: JSON.stringify(change(tableOf(chart))) } })
  const hasLabels = current.categories.length > 0
  const groups = chart.groups ?? []
  const bubbles = current.sizes.length > 0
  const kind = CHART_KINDS.findIndex((k) => k.kind === chart.kind && k.grouping === chart.grouping)
  /** Cells copied from a spreadsheet go in from the one they're pasted in on. */
  const paste = (row: number, what: DataCell['what'] = 'value') => (e: React.ClipboardEvent) => {
    const text = e.clipboardData.getData('text/plain')
    if (!chart.grows || !/[\t\n]/.test(text.trim())) return
    e.preventDefault()
    const next = pasted(tableOf(chart), { row, what, series }, text, current.numeric, chart.growsSeries)
    if (next) setTable(() => next)
    else void showError('Some of what was copied isn’t a number.', 'Couldn’t paste')
  }
  return (
    <Section title="Chart">
      {chart.grows && !chart.newer && (
        <SelectField
          label="Type"
          value={kind < 0 ? null : String(kind)}
          options={CHART_KINDS.map((k, i) => ({ value: String(i), label: k.label }))}
          onChange={(value) => setTable((table) => ({ ...table, kind: CHART_KINDS[Number(value)].kind, grouping: CHART_KINDS[Number(value)].grouping }))}
        />
      )}
      <TextEntry label="Chart title" value={chart.title} commit={(value) => edit('title', value)} />
      {chart.axes && (
        <div className="grid-2">
          <TextEntry label={chart.kind === 'scatter' ? 'X axis title' : 'Category axis title'} value={chart.axes[0]} commit={(value) => edit('categoryTitle', value)} />
          <TextEntry label={chart.kind === 'scatter' ? 'Y axis title' : 'Value axis title'} value={chart.axes[1]} commit={(value) => edit('valueTitle', value)} />
        </div>
      )}
      {chart.kind && <SelectField label="Legend" value={chart.legend ?? 'none'} options={LEGENDS} onChange={(value) => edit('legend', value)} />}
      {chart.series.length > 1 && (
        <SelectField
          label="Series"
          value={String(series)}
          options={chart.series.map((s, i) => ({ value: String(i), label: s.name || `Series ${i + 1}` }))}
          onChange={(value) => { setSelected(Number(value)); setPage(0) }}
        />
      )}
      <div className="grid-2" key={series}>
        <TextEntry label="Series name" value={current.name} commit={(value) => edit('name', value)} onPaste={paste(-1)} />
        <ColorField label="Series color" value={current.color} onChange={(hex) => edit('color', hex)} />
      </div>
      {chart.growsSeries && (
        <ActGrid>
          <Act
            icon={<Plus size={15} />}
            label="Add series"
            onClick={() => {
              setTable(withSeries)
              setSelected(chart.series.length)
            }}
          />
          <Act icon={<Trash2 size={15} />} label="Delete series" disabled={chart.series.length < 2} onClick={() => setTable((t) => ({ ...t, series: t.series.filter((_, i) => i !== series) }))} />
        </ActGrid>
      )}
      {pages > 1 && (
        <SelectField
          label="Points"
          value={String(start / size)}
          options={Array.from({ length: pages }, (_, i) => ({
            value: String(i),
            label: `${i * size + 1} to ${Math.min(current.values.length, (i + 1) * size)}`,
          }))}
          onChange={(value) => setPage(Number(value))}
        />
      )}
      <div className="pptx-chart-data" key={`data${series}-${start}`}>
        <div className="row faint">
          {groups.map((_, g) => <span key={g}>Group</span>)}
          <span>{hasLabels ? (current.numeric ? 'X' : 'Category') : 'Point'}</span>
          <span>{current.numeric ? 'Y' : 'Value'}</span>
          {bubbles && <span>Size</span>}
          {!!current.colors.length && <span className="pptx-point-color" />}
          {chart.grows && <span className="pptx-point-delete" />}
        </div>
        {current.values.slice(start, start + size).map((v, index) => {
          const i = start + index
          return (
            <div key={i} className="row">
              {groups.map((group, g) => !chart.grows ? <span key={g}>{group[i] ?? ''}</span> : (
                <TextEntry key={g} label={`Group ${i + 1}`} value={group[i] ?? ''} commit={(text) => setTable((t) => ({ ...t, groups: t.groups?.map((was, n) => (n === g ? was.map((old, r) => (r === i ? text : old)) : was)) }))} />
              ))}
              {i < current.categories.length ? (
                <TextEntry label={`Category ${i + 1}`} numeric={current.numeric} value={current.categories[i]} commit={(text) => edit('category', text, i)} onPaste={paste(i, 'x')} />
              ) : <span>{i + 1}</span>}
              <TextEntry label={`Value ${i + 1}`} numeric value={String(v ?? '')} commit={(text) => edit('value', text, i)} onPaste={paste(i)} />
              {bubbles && <TextEntry label={`Size ${i + 1}`} numeric value={current.sizes[i] ?? ''} commit={(text) => edit('size', text, i)} onPaste={paste(i, 'size')} />}
              {current.colors[i] && (
                <input className="pptx-point-color" type="color" aria-label={`Point ${i + 1} color`} value={current.colors[i]} onChange={(e) => edit('pointColor', e.currentTarget.value, i)} />
              )}
              {chart.grows && (
                <IconButton
                  label={`Delete row ${i + 1}`}
                  size="sm"
                  disabled={current.values.length < 2}
                  onClick={() => setTable((t) => withoutRow(t, i))}
                >
                  <Trash2 size={13} />
                </IconButton>
              )}
            </div>
          )
        })}
      </div>
      {chart.grows && (
        <ActGrid columns={1}>
          <Act
            icon={<Plus size={15} />}
            label="Add row"
            onClick={() => {
              setTable((t) => withRow(t, current.numeric))
              setPage(Math.floor(current.values.length / size))
            }}
          />
        </ActGrid>
      )}
    </Section>
  )
}

/** A text field that commits on Enter or when it's left. A `caption` shows in it, before the text. */
function TextEntry({ label, caption, value, numeric, commit, onPaste }: { label: string; caption?: string; value: string; numeric?: boolean; commit: (text: string) => void; onPaste?: (e: React.ClipboardEvent) => void }) {
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  return (
    <TextField
      aria-label={label}
      label={caption}
      placeholder={numeric || caption ? '' : label}
      value={draft}
      inputMode={numeric ? 'decimal' : undefined}
      onPaste={onPaste}
      onChange={(e) => setDraft(e.currentTarget.value)}
      onKeyDown={(e) => {
        if (e.key === 'Escape') e.currentTarget.value = value
        if (e.key === 'Enter' || e.key === 'Escape' || ((e.metaKey || e.ctrlKey) && e.key === 's')) e.currentTarget.blur()
      }}
      onBlur={(e) => {
        const next = numeric ? e.currentTarget.value.trim() : e.currentTarget.value
        setDraft(value)
        if (next !== value && (!numeric || !next || Number.isFinite(Number(next)))) commit(next)
      }}
    />
  )
}
