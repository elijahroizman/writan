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
  Circle,
  Copy,
  Crop,
  Diamond,
  EyeOff,
  FileSpreadsheet,
  FlipHorizontal2,
  FlipVertical2,
  Group,
  Image as ImageIcon,
  Italic,
  Link,
  List,
  Palette,
  Pencil,
  ListOrdered,
  Minus,
  MonitorPlay,
  MoveDown,
  MoveRight,
  MoveUp,
  Play,
  Plus,
  RectangleHorizontal,
  SendToBack,
  Shapes,
  Sigma,
  Square,
  Star,
  Strikethrough,
  Table,
  Trash2,
  Triangle,
  Type,
  Underline,
  Ungroup,
  Video,
} from 'lucide-react'
import type { ReactNode } from 'react'
import { memo, useEffect, useState } from 'react'
import { useCollab } from '../../collab/state'
import { Act, ActGrid, Count, InspectorBlocks, Tools } from '../blocks'
import { CheckSection } from '../../check/CheckSection'
import type { MenuEntry } from '../../components/ui'
import { withKeys } from '../../state/shortcuts'
import { Button, ColorField, IconButton, normalizeHex, NumberField, PopoverMenu, Section, Segmented, SelectField, TableSizePicker, TextField } from '../../components/ui'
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
import type { ChartInfo, ShapeLook, SlidesEngine, TextLook } from '../../engine/slides/engine'
import { LinkedExcelSection } from '../../links/LinkedExcelSection'
import type { ExcelLink, ExcelLinksController } from '../../links/excelLinks'
import { MathInspectorSection } from '../../math/MathInspectorSection'
import { hasText } from './types'

type TextStyle = Partial<TextLook>
type ShapeStyle = Partial<ShapeLook>
type ShapeKind = string

const SHAPES: { kind: ShapeKind; label: string; icon: ReactNode }[] = [
  { kind: 'rect', label: 'Rectangle', icon: <Square size={14} /> },
  { kind: 'roundRect', label: 'Rounded rectangle', icon: <RectangleHorizontal size={14} /> },
  { kind: 'ellipse', label: 'Oval', icon: <Circle size={14} /> },
  { kind: 'triangle', label: 'Triangle', icon: <Triangle size={14} /> },
  { kind: 'diamond', label: 'Diamond', icon: <Diamond size={14} /> },
  { kind: 'star5', label: 'Star', icon: <Star size={14} /> },
  { kind: 'rightArrow', label: 'Arrow', icon: <MoveRight size={14} /> },
  { kind: 'line', label: 'Line', icon: <Minus size={14} /> },
]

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
}) {
  const { engine, slides, activeIndex, selectedSlides } = deck
  const el = deck.selectedElement
  const count = deck.selectedIds.length
  const slide = slides[activeIndex]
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
              <ArrangeSection deck={deck} el={el} update={update} onArrange={onArrange} canArrange={canArrange} onCrop={onCrop} onEdit={onEditImage} />
            ) : null,
          link: count === 1 && el ? <LinkSection engine={engine} elId={el.id} url={el.link?.url} onPlayVideo={onPlayVideo} /> : null,
          slide:
            count === 0 && !el ? (
              selectedSlides.length > 1 ? (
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
                </Section>
              ) : null
            ) : null,
          transition:
            count === 0 && !el ? (
              selectedSlides.length > 1 ? (
                <TransitionSection deck={deck} indexes={selectedSlides} />
              ) : slide ? (
                <TransitionSection deck={deck} indexes={[activeIndex]} />
              ) : null
            ) : null,
          design: <DesignSection engine={engine} tabId={tabId} />,
          'linked-excel': (
            <LinkedExcelInspectorSection
              excelLinks={excelLinks}
              activeTag={el?.linkTag}
              onOpenExcelModal={onOpenExcelModal}
              onOpenExcelSource={onOpenExcelSource}
            />
          ),
          present: <PresentSection hasSlides={slides.length > 0} onPresent={onPresent} />,
          check: <CheckSection doc={{ kind: 'pptx', engine }} />,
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
}: {
  engine: SlidesEngine
  onInsertImage: () => void
  onInsertTable: (rows: number, cols: number) => void
  onInsertVideo: (url: string) => Promise<boolean>
  onNewSlide: (anchor: { x: number; y: number }) => void
  onOpenExcelModal: () => void
  onOpenMathModal: () => void
}) {
  const [shapeMenu, setShapeMenu] = useState<{ x: number; y: number } | null>(null)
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
          <Act icon={<FileSpreadsheet size={15} />} label="Excel" title="Link a live range or chart from an open Excel workbook" onMouseDown={(e) => e.preventDefault()} onClick={onOpenExcelModal} />
          <Act icon={<Video size={15} />} label="Video" active={videoOpen} onMouseDown={(e) => e.preventDefault()} onClick={() => setVideoOpen(!videoOpen)} />
          <Act icon={<Sigma size={15} />} label="Equation" title={withKeys('Insert LaTeX math', 'pptx.math')} onMouseDown={(e) => e.preventDefault()} onClick={onOpenMathModal} />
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
      {shapeMenu && (
        <PopoverMenu
          anchor={shapeMenu}
          onClose={() => setShapeMenu(null)}
          items={SHAPES.map<MenuEntry>((s) => ({
            label: s.label,
            icon: s.icon,
            onSelect: () => {
              engine.run({ cmd: 'insertShape', preset: s.kind })
            },
          }))}
        />
      )}
    </>
  )
})

const DesignSection = memo(function DesignSection({ engine, tabId }: { engine: SlidesEngine; tabId: string }) {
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

function UrlField({ placeholder, submitLabel, initial = '', autoFocus = false, onSubmit, onClear }: { placeholder: string; submitLabel: string; initial?: string; autoFocus?: boolean; onSubmit: (url: string) => void; onClear?: () => void }) {
  const [value, setValue] = useState(initial)
  const [busy, setBusy] = useState(false)
  useEffect(() => setValue(initial), [initial])
  const submit = async () => {
    if (!value.trim()) return
    setBusy(true)
    try {
      await onSubmit(value.trim())
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="url-field">
      <TextField
        icon={<Link size={13} className="faint" />}
        value={value}
        placeholder={placeholder}
        autoFocus={autoFocus}
        onChange={(e) => setValue(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') void submit()
        }}
      />
      <div className="row">
        <Button variant="primary" disabled={!value.trim() || busy} onClick={() => void submit()}>
          {busy ? 'Adding…' : submitLabel}
        </Button>
        {onClear && initial && <Button onClick={onClear}>Remove</Button>}
      </div>
    </div>
  )
}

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
        <Button disabled={count < 2} onClick={() => engine.run({ cmd: 'group' })} title={withKeys('Group', 'pptx.group')}>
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

function ChartSection({ engine, id, chart }: { engine: SlidesEngine; id: number; chart: ChartInfo }) {
  const [selected, setSelected] = useState(0)
  const series = Math.min(selected, chart.series.length - 1)
  const current = chart.series[series]
  const [page, setPage] = useState(0)
  const size = 50
  const pages = Math.ceil(current.values.length / size)
  const start = Math.max(0, Math.min(page, pages - 1)) * size
  const edit = (field: string, value: string, point = 0) => engine.run({ cmd: 'editChart', id, edit: { series, field, value, point } })
  const hasLabels = current.categories.length > 0
  const bubbles = current.sizes.length > 0
  return (
    <Section title="Chart">
      <ChartField label="Chart title" value={chart.title} commit={(value) => edit('title', value)} />
      {chart.series.length > 1 && (
        <SelectField
          label="Series"
          value={String(series)}
          options={chart.series.map((s, i) => ({ value: String(i), label: s.name || `Series ${i + 1}` }))}
          onChange={(value) => { setSelected(Number(value)); setPage(0) }}
        />
      )}
      <div className="grid-2" key={series}>
        <ChartField label="Series name" value={current.name} commit={(value) => edit('name', value)} />
        <ColorField label="Series color" value={current.color} onChange={(hex) => edit('color', hex)} />
      </div>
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
          <span>{hasLabels ? (current.numeric ? 'X' : 'Category') : 'Point'}</span>
          <span>{current.numeric ? 'Y' : 'Value'}</span>
          {bubbles && <span>Size</span>}
          {!!current.colors.length && <span className="pptx-point-color" />}
        </div>
        {current.values.slice(start, start + size).map((v, index) => {
          const i = start + index
          return (
            <div key={i} className="row">
              {i < current.categories.length ? (
                <ChartField label={`Category ${i + 1}`} numeric={current.numeric} value={current.categories[i]} commit={(text) => edit('category', text, i)} />
              ) : <span>{i + 1}</span>}
              <ChartField label={`Value ${i + 1}`} numeric value={String(v ?? '')} commit={(text) => edit('value', text, i)} />
              {bubbles && <ChartField label={`Size ${i + 1}`} numeric value={current.sizes[i] ?? ''} commit={(text) => edit('size', text, i)} />}
              {current.colors[i] && (
                <input className="pptx-point-color" type="color" aria-label={`Point ${i + 1} color`} value={current.colors[i]} onChange={(e) => edit('pointColor', e.currentTarget.value, i)} />
              )}
            </div>
          )
        })}
      </div>
    </Section>
  )
}

function ChartField({ label, value, numeric, commit }: { label: string; value: string; numeric?: boolean; commit: (text: string) => void }) {
  const [draft, setDraft] = useState(value)
  useEffect(() => setDraft(value), [value])
  return (
    <TextField
      aria-label={label}
      placeholder={numeric ? '' : label}
      value={draft}
      inputMode={numeric ? 'decimal' : undefined}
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
