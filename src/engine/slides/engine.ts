// A presentation open in the engine: the WebAssembly document, its slides and their drawings
// (kept per slide until the slide changes), the selection, and what the inspector reads.

import { DESIGNS } from './designs'
import type { AltText } from '../alt'
import type { FillLook, LineLook, Looks } from '../looks'
import { host, preloadFonts } from '../host'
import { OfficeEngineBase, openHeldEngine } from '../base'
import { expectKind, loadEngine } from '../load'
import { loadOnDemand, loadOnDemandToOpen, sendOnDemandIfWanted, startOnDemand, stopWaiting } from '../onDemand'
import type { PaintItem } from '../paint'
import { itemsHtml } from '../paint'
import { darkHtml, darkPage, slidePaper } from '../pageColors'
import { BASE_FONTS } from '../preload'
import { inCurrentFormat } from '../import/client'
import { SlidePhotos } from './photos'
import { letGoOfSlides } from './slideClipboard'
import { SmallPictures } from './thumbs'
import { giveMathFont, mathFont, sendMathFontIfWanted } from '../../math/mathFont'
import type { SlidesDoc } from '../wasm/office_slides_wasm'

export { DESIGNS }

export interface Transition {
  kind: string
  direction?: string
  durationMs?: number
  onClick: boolean
  afterMs?: number
}

/** One animation effect (`timing::FxView` in Rust). */
export interface SlideEffect {
  /** The shape it's on, and the first and last paragraph when it's on some of its text. */
  frame?: string
  paragraphs?: [number, number]
  /** `entr`, `exit`, `emph` or `path`. */
  class: string
  /** PowerPoint's number for it: 1 Appear, 2 Fly In, 10 Fade… And its variant, such as where it comes from. */
  preset: number
  subtype: number
  start: 'click' | 'with' | 'after'
  delayMs: number
  durationMs: number
  /** How many times it plays, 0 for until the next click. */
  repeat: number
  /** Set when its text plays a word or a letter at a time, each starting `gap` percent of its length after the one
   *  before, so all of it takes `spreadMs` more. */
  pieces?: 'words' | 'letters'
  gap?: number
  spreadMs?: number
  /** The part of a chart or diagram it's on, and how that comes in. */
  part?: string
  build?: Exclude<AnimationBuild, 'whole'>
  /** What becomes of its shape once it has played. */
  after?: AfterAnimation
  sound?: AnimationSound
  /** Where a motion path goes. */
  path?: string
  /** What it does, as PowerPoint writes it: a `p:cTn`. */
  markup: string
}

/** How a chart comes in: whole, by series or category, or by each point of those. A diagram by its shapes or levels. */
export type AnimationBuild = 'whole' | 'series' | 'category' | 'seriesPoints' | 'categoryPoints' | 'each' | 'level'

/** It turns a color (`RRGGBB`, or a theme's name for one) with the next click, or goes at once or with that. */
export type AfterAnimation = { do: 'dim'; color: string } | { do: 'hide' } | { do: 'hideNext' }

/** What's heard as it starts: one of the presentation's sounds, or nothing more of the last. */
export type AnimationSound = { do: 'none' } | { do: 'stop' } | { do: 'play'; media: string; name: string }

/** Effects in the order they play: on the slide's own clicks, or on a click on the shape `trigger`. */
export interface AnimationSequence {
  trigger?: string
  effects: SlideEffect[]
}

/** An effect: its sequence, and its place there. */
export type EffectPlace = [sequence: number, at: number]

/** A change to a slide's animations (`timing::Op` in Rust). */
export type AnimationOp =
  | { do: 'add'; frame: number; paragraphs?: boolean; markup: string; start?: SlideEffect['start']; trigger?: number; at?: number }
  | { do: 'replace'; on: EffectPlace[]; markup: string }
  | { do: 'set'; on: EffectPlace[]; start?: SlideEffect['start']; delayMs?: number; durationMs?: number; repeat?: number; sound?: AnimationSound; path?: string }
  | { do: 'build'; on: EffectPlace[]; by: AnimationBuild }
  | { do: 'paragraphs'; on: EffectPlace[]; each: boolean }
  | { do: 'move'; on: EffectPlace[]; to: number }
  | { do: 'trigger'; on: EffectPlace[]; trigger: number | null }
  | { do: 'remove'; on: EffectPlace[] }

/** The date on a slide: today's, as a field of type `format` shows it, or only `text`. */
export interface SlideDate {
  format: string | null
  text: string
  lang?: string
}

/** The slide number, date and footer a slide shows. */
export interface Footers {
  number: boolean
  date: SlideDate | null
  footer: string | null
}

/** A comment on a slide, or a reply (`comments::PostView` in Rust). */
export interface SlidePost {
  id: string
  author: string
  /** Without a zone when the file doesn't say which it's in. */
  date: string
  text: string
  /** Each an emoji, and who reacted with it. */
  reactions?: { emoji: string; by: string[] }[]
}

/** Who a comment is for, by when (`2027-01-31`), and whether it's done. */
export interface CommentTask {
  to: string[]
  due?: string
  done: boolean
}

export interface SlideComment extends SlidePost {
  replies: SlidePost[]
  resolved: boolean
  task?: CommentTask
  /** The shape it's on, and where in its text if it's on some of it. None for one on the slide. */
  frame?: string
  range?: [number, number]
  /** The words it's on, or what's in the shape. */
  quote: string
  /** Those words or the shape are gone. */
  lost: boolean
  /** Where its mark was put, in slide pixels from the corner of what it's on. */
  at?: [number, number]
}

/** What a new comment is on: some words, a table's cell, a shape or the slide. */
export type CommentTarget = Pick<SlideComment, 'frame' | 'range' | 'quote'> & { cell?: [row: number, column: number] }

/** What to do with a comment (`comments::CommentOp` in Rust). `on` is a comment's id, and `post` a reply's. */
export type SlideCommentOp =
  | { do: 'add'; target: CommentTarget; author: string; text: string }
  | { do: 'reply'; on: string; author: string; text: string }
  | { do: 'edit'; on: string; post?: string; text: string }
  | { do: 'resolve'; on: string; resolved: boolean }
  | { do: 'delete'; on: string; post?: string }
  | { do: 'place'; on: string; x: number; y: number }

export interface SlideInfo {
  id: string
  hidden: boolean
  layout: string | null
  layoutName: string | null
  notes: string
  /** A title slide, which footers can be kept off. */
  title?: boolean
  footers: Footers
  transition?: Transition
  /** Whether anything on it is animated. */
  animated?: boolean
  /** Oldest first. */
  comments?: SlideComment[]
  revision: number
}

/** A section of slides: the next `count` in the deck. */
export interface SectionInfo {
  id: string
  name: string
  count: number
}


/** A layout or master being edited as a slide. */
export interface DesignInfo {
  id: string
  index: number
  name: string
  master: boolean
  /** How many slides are on it. */
  slides: number
  /** The kinds of placeholder it has. */
  placeholders: string[]
  revision: number
}

export interface Behind {
  /** Whether it has a background of its own, and not its layout's or master's. */
  own: boolean
  /** The color it shows, or about what it comes to. */
  color: string | null
  fill: FillLook | null
  /** Whether the master's shapes show on it. */
  master: boolean
}

export interface LayoutInfo {
  path: string
  name: string
  type: string | null
}

export interface TextLook {
  fontFamily: string | null
  fontSize: number | null
  bold: boolean
  italic: boolean
  underline: boolean
  strikethrough: boolean
  color: string | null
  align: 'left' | 'center' | 'right' | 'justify'
}

export interface ShapeLook {
  fillMode: 'solid' | 'none'
  fillColor: string | null
  strokeColor: string | null
  strokeWidth: number
  /** What it's filled with, when that isn't one color. */
  fillKind?: 'gradient' | 'pattern' | 'picture'
  /** Its shadow, glow, soft edges, reflection and 3-D look, by name, if it has any. */
  effects?: string[]
}

export type ChartKind = 'column' | 'bar' | 'line' | 'area' | 'pie' | 'doughnut' | 'scatter'
export type ChartGrouping = 'standard' | 'stacked' | 'percentStacked'

/** All of a chart's data (`chart_table::ChartTable` in Rust). Without a kind it stays the one it is. */
export interface ChartTable {
  kind?: ChartKind
  grouping: ChartGrouping
  /** Or the x values of a scatter or bubble chart, when its series share them. */
  categories: string[]
  /** What the categories are grouped in, the widest groups first, each said on its first row. */
  groups?: string[][]
  /** `x` is there when each series has its own, and `sizes` for bubbles. `from`: which series of the chart it was. */
  series: { name: string; values: (number | null)[]; x?: string[]; sizes?: (number | null)[]; from?: number }[]
  /** Which row of the chart each was, when that changes. */
  rows?: (number | null)[]
  /** Whether the series say which ones they were. Otherwise they're the same ones, in order. */
  tracked?: boolean
}

export interface ChartInfo {
  title: string
  /** Null for a combination, and kinds Writan doesn't make. */
  kind: ChartKind | null
  grouping: ChartGrouping
  legend: 'right' | 'bottom' | 'top' | 'left' | null
  /** The titles of its category and value axes, if it has those. */
  axes: [string, string] | null
  /** Whether rows can be added and taken out, and series too. */
  grows: boolean
  /** A waterfall, treemap or another kind Office 2016 brought, which it stays. */
  newer?: boolean
  growsSeries: boolean
  /** What its categories are grouped in, the widest groups first. */
  groups?: string[][]
  series: {
    name: string
    color: string
    categories: string[]
    numeric: boolean
    values: (number | null)[]
    sizes: string[]
    colors: string[]
  }[]
}

/** What a shape's handles change, by DrawingML's names: how round a corner is, how long an arrow's head. */
export type ShapeAdjustment = [name: string, value: number]

/** The selected shape with one of its handles dragged somewhere, in its box's pixels before it's flipped and turned. */
export interface Adjusting {
  values: ShapeAdjustment[]
  /** Its outline, an SVG path. */
  path: string
  handles: [number, number][]
}

/** What a line's end can be attached to: a shape, its box and where on it lines attach. */
export type LineSites = [shape: string, box: Omit<Box, 'id'>, sites: [number, number][]]

/** A line while something's dragged: its box, and its outline in that before it's flipped and turned, an SVG path. */
export interface LinePreview extends Box {
  flipH: boolean
  flipV: boolean
  path: string
}

/** The cells selected in a table: the line on each side of them and between them, and their fill, or null for what isn't alike. */
export interface CellsLook {
  canMerge: boolean
  /** They're one cell, which can be split. */
  one: boolean
  borders: Record<string, LineLook | null>
  fill: FillLook | null
}

/** How the selected words or cells look, or all the text in the shapes picked: null for what isn't alike. */
export type SelectedText = { [K in keyof TextLook]: TextLook[K] | null } & {
  script: 'super' | 'sub' | 'none' | null
  /** A color, or `none`. */
  highlight: string | null
  /** Times a single line's, or an exact height like `24 pt`. */
  lineSpacing: number | string | null
  /** In its list, 0 to 8. */
  level: number | null
  /** Points. */
  spaceBefore: number | null
  spaceAfter: number | null
  /** Not in a table. */
  columns?: number | null
  columnGap?: number | null
}

/** How a video or sound plays: with a click, or `auto` by itself (`timing::Playing` in Rust). */
export interface ClipPlaying {
  auto: boolean
  loops: boolean
  muted: boolean
  /** Milliseconds. */
  length: number
}

/** A video or sound on a slide (`clips::Clip` in Rust). */
export interface SlideClip extends ClipPlaying {
  video: boolean
  /** Its bytes' media id, or where it is when it isn't in the file. */
  media?: string
  link?: string
  /** What's left out at its start and its end, in milliseconds. */
  trim?: [start: number, end: number]
}

/** A frame on a slide, as the inspector reads it. Positions in slide pixels. */
export interface Element {
  id: string
  type: 'text' | 'shape' | 'connector' | 'image' | 'table' | 'group' | 'chart' | 'other'
  name: string
  linkTag?: string
  mathTag?: string
  /** Left out for one whose description says what Writan made it from: a linked object, an equation. */
  alt?: AltText
  x: number
  y: number
  width: number
  height: number
  rotation: number
  flipHorizontal: boolean
  flipVertical: boolean
  link?: { url?: string; anchor?: string; tooltip?: string }
  /** Where a click goes in a slideshow: `nextslide`, `previousslide`, `firstslide`, `lastslide`, `lastslideviewed`, `endshow`, or `slide:` and a slide's id. */
  jump?: string
  textStyle?: TextLook
  clip?: SlideClip
  shapeStyle?: ShapeLook
  /** Which of Office's preset shapes it is (`rightArrow`), unless its outline is its own, and the adjustments it sets. */
  preset?: string
  adjust?: ShapeAdjustment[]
  /** The shapes a line's two ends are attached to. */
  attached?: [string | null, string | null]
  table?: { rows: number; columns: number; lastRowText: boolean; lastColumnText: boolean; header: boolean; banded: boolean; style: string | null; textStyle?: TextLook }
  text: string
  placeholder?: string
  /** A placeholder still where its layout puts it. */
  fromLayout?: boolean
  /** A SmartArt diagram with shapes that can be animated one by one. */
  diagram?: boolean
  children?: Element[]
  media?: string
  crop?: [number, number, number, number]
}

export interface Box {
  id: string
  x: number
  y: number
  w: number
  h: number
  rot: number
}

export interface TextOverlay {
  frame: string
  x: number
  y: number
  w: number
  h: number
  rot: number
  caret?: [number, number, number]
  rects: [number, number, number, number][]
}

export interface DeckState {
  active: number
  frames: string[]
  editing: string | null
  canUndo: boolean
  canRedo: boolean
  dirty: boolean
  boxes: Box[]
  /** Where the handles that change the one shape selected are, as in `Adjusting`. */
  handles: [number, number][]
  text: TextOverlay | null
  restack: string[]
}

/** What a deck sets for all its slides, besides its theme. */
interface Setup {
  width: number
  height: number
  firstNumber: number
  footersOnTitles: boolean
}

const NO_ANIMATIONS: AnimationSequence[] = []
const themeBytesCache = new Map<string, Uint8Array>()
const themeLoads = new Map<string, Promise<Uint8Array>>()
const MAX_THEME_CACHE = 4
const MAX_DRAWN_SLIDES = 256
const MAX_QUERY_CACHE = 16
const PURE_TEXT_CMDS = new Set([
  'insertText',
  'backspace',
  'deleteText',
  'moveCaret',
  'textClick',
  'textDrag',
  'enter',
  'lineBreak',
  'tab',
  'selectAllText',
])

/** Gives the module the math font, fetched meanwhile, once `code` has loaded what takes it. */
async function sendMathFont(engine: typeof import('../wasm/office_slides_wasm'), code: Promise<void> | null) {
  await Promise.all([engine.hasMathFont() ? null : mathFont(), code])
  if (engine.hasOnDemand()) await giveMathFont(engine)
}

function setBounded<K, V>(map: Map<K, V>, key: K, value: V, limit = MAX_QUERY_CACHE) {
  map.delete(key)
  map.set(key, value)
  if (map.size > limit) {
    const oldest = map.keys().next().value
    if (oldest !== undefined) map.delete(oldest)
  }
}

/** A slide's HTML for the screen, and its real background when it's drawn for a dark page. */
export interface ScreenSlide {
  html: string
  paper: string | null
}
// The built-in themes are files beside the engine, not inside it: the WASM stays 170 KB smaller
// and a theme downloads only when someone picks it. One copy, in the crate its tests read.
const THEME_URLS = import.meta.glob<string>('../../../crates/office-slides/assets/themes/*.pptx', { query: '?url', import: 'default', eager: true })

function fetchThemeBytes(name: string): Promise<Uint8Array> {
  const cached = themeBytesCache.get(name)
  if (cached) {
    setBounded(themeBytesCache, name, cached, MAX_THEME_CACHE)
    return Promise.resolve(cached)
  }
  let pending = themeLoads.get(name)
  if (!pending) {
    const url = THEME_URLS[`../../../crates/office-slides/assets/themes/${name}.pptx`]
    pending = (url ? fetch(url) : Promise.reject(new Error(`Unknown theme ${name}`)))
      .then((res) => {
        if (!res.ok) throw new Error(`Could not load theme ${name}`)
        return res.arrayBuffer()
      })
      .then((buf) => {
        const bytes = new Uint8Array(buf)
        setBounded(themeBytesCache, name, bytes, MAX_THEME_CACHE)
        themeLoads.delete(name)
        return bytes
      })
      .catch((err) => {
        themeLoads.delete(name)
        throw err
      })
    themeLoads.set(name, pending)
  }
  return pending
}

export class SlidesEngine extends OfficeEngineBase<SlidesDoc> {
  readonly kind = 'slides'
  width = 1280
  height = 720
  /** The first slide's number. */
  firstNumber = 1
  /** Whether title slides show the slide number, date and footer. */
  footersOnTitles = true
  slides: SlideInfo[] = []
  layouts: LayoutInfo[] = []
  /** The layouts and masters, each master before its layouts, once they've been opened for editing. */
  designs: DesignInfo[] = []
  /** The sections in order, each with the next `count` slides; none in most decks. */
  sections: SectionInfo[] = []
  theme: { name: string; heading: string; body: string; colors: Record<string, string> }
  readonly themes: string[]
  state: DeckState = { active: 0, frames: [], editing: null, canUndo: false, canRedo: false, dirty: false, boxes: [], handles: [], text: null, restack: [] }
  /** The active slide's frames. */
  elements: Element[] = []
  /** Bumped when the slide list's JSON changes (content, notes, transitions, order). */
  slidesVersion = 0
  /** The JSON the slides and elements were last parsed from: unchanged ones keep their objects. */
  private slidesJson = ''
  private sectionsJson = '[]'
  private elementsJson = ''
  private elementsActive = -1
  private layoutsJson = ''
  private designsJson = '[]'
  private themeJson = ''
  private inspectedChart?: { slide: number; id: number; revision: number; theme: number; info: ChartInfo | null }
  private lastVersions = [-1, -1, -1, -1, -1]
  private looksVer = 0
  private textVer = 0
  private cellsVer = 0
  private themeColorsCache = new Map<string, string>()
  private themeAtCache = new Map<string, { json: string; value: SlidesEngine['theme'] }>()
  private backgroundCache = new Map<string, Behind>()
  private looksCache: { key: string; json: string } | null = null
  private selectedTextCache: { key: string; json: string } | null = null
  private tableCellsCache: { key: string; json: string } | null = null
  private drawn = new Map<string, { revision: number; html: string; mediaIds: Set<string>; screen?: ScreenSlide & { key: string; from: string } }>()
  private mediaListeners = new Set<() => void>()
  /** Smaller copies of its pictures, for the thumbnails. */
  readonly small = new SmallPictures(this.media)
  /** Its big photos, for the slide itself and the slideshow. */
  readonly photos = new SlidePhotos(this.media)
  private themeChoice = 0
  /** Under way while WordArt's letters are read. */
  private outlining: Promise<void> | null = null
  /** Goes up when a picture arrives after the slides were drawn (an equation, a converted metafile), so they draw again. */
  mediaVersion = 0
  /** Goes up when drawn slide HTML is invalidated without changing slide revisions (late media or font load). */
  paintVersion = 0
  private sawOnDemand: boolean

  protected get drawRevision() {
    return this.slidesVersion
  }

  private constructor(
    doc: SlidesDoc,
    release: () => void,
    private readonly module: typeof import('../wasm/office_slides_wasm'),
    meta: { setup: Setup; themeJson: string; theme: SlidesEngine['theme']; themes: string[] },
  ) {
    super(doc, release, 'p', {
      onLateMedia: () => {
        const arrived = this.media.takeLateIds()
        if (arrived.length > 0) {
          for (const [slideId, entry] of this.drawn) {
            for (const id of arrived) {
              if (entry.mediaIds.has(id)) {
                this.drawn.delete(slideId)
                break
              }
            }
          }
        } else {
          this.drawn.clear()
        }
        this.mediaVersion++
        this.paintVersion++
        for (const f of this.mediaListeners) f()
      },
      onFonts: () => {
        this.drawn.clear()
        this.paintVersion++
        this.refresh()
      },
    })
    Object.assign(this, meta.setup)
    this.themeJson = meta.themeJson
    this.theme = meta.theme
    this.themes = meta.themes
    this.sawOnDemand = !!module.hasOnDemand()
  }

  /** Subscribes only to late-media / equation arrivals (avoids re-running SlideImage on every edit). */
  subscribeMedia = (f: () => void) => {
    this.mediaListeners.add(f)
    return () => {
      this.mediaListeners.delete(f)
    }
  }

  getMediaVersion = () => this.mediaVersion

  private clearQueryCaches() {
    this.themeColorsCache.clear()
    this.themeAtCache.clear()
    this.backgroundCache.clear()
    this.looksCache = null
    this.selectedTextCache = null
    this.tableCellsCache = null
    this.looksVer++
    this.textVer++
    this.cellsVer++
  }

  protected override beforeDispose() {
    stopWaiting('slides', this.onDemandArrived)
    this.inspectedChart = undefined
    this.drawn.clear()
    this.slidesJson = ''
    this.elementsJson = ''
    this.sectionsJson = '[]'
    this.layoutsJson = ''
    this.designsJson = '[]'
    this.themeJson = ''
    this.elementsActive = -1
    this.slides = []
    this.elements = []
    this.layouts = []
    this.designs = []
    this.sections = []
    this.clearQueryCaches()
    this.animated.clear()
    letGoOfSlides(this)
    this.small.dispose()
    this.photos.dispose()
    this.mediaListeners.clear()
  }

  /** Opens a PowerPoint file, or a new deck for `null`. */
  static open(bytes: Uint8Array | null): Promise<SlidesEngine> {
    return openHeldEngine<SlidesEngine>('slides', async (release, track, trackDoc) => {
      const engineReady = loadEngine('slides')
      engineReady.catch(() => {})
      const fontsReady = preloadFonts(BASE_FONTS)
      expectKind(bytes, 'slides')
      if (bytes) bytes = await inCurrentFormat(bytes, 'slides')
      if (bytes) startOnDemand(bytes, 'slides')
      const [engine] = await Promise.all([engineReady, fontsReady])
      const doc = trackDoc(new engine.SlidesDoc(bytes ?? new Uint8Array(), host))
      // Read initial metadata before super() registers font listeners and a stylesheet.
      const setup = JSON.parse(doc.setup()) as Setup
      const themeJson = doc.theme()
      const theme = JSON.parse(themeJson) as SlidesEngine['theme']
      const themes = JSON.parse(doc.themes()) as string[]
      // Features whose code lives in office_slides_on_demand.wasm load before first paint, and
      // equations get their math font once that code is ready.
      const code = doc.needsOnDemand() ? loadOnDemandToOpen('slides', engine) : null
      await Promise.all([code, doc.hasMath() ? sendMathFont(engine, code).catch(() => {}) : null])
      const e = track(new SlidesEngine(doc, release, engine, { setup, themeJson, theme, themes }))
      // WordArt is drawn from its letters' outlines, so a deck with any gets them before its first
      // paint, unless their worker is busy (with a long export).
      const outlined = e.outlined()
      if (outlined) await Promise.race([outlined, new Promise((done) => setTimeout(done, 1500))])
      e.refresh()
      return e
    })
  }

  get commandsHere() {
    return !!this.module.hasOnDemand()
  }

  /** Loads `office_slides_on_demand.wasm` for split drawing and editing commands. */
  async loadCommands(): Promise<void> {
    await loadOnDemand('slides', this.module)
    if (!this.disposed) this.onDemandArrived()
  }

  /** Whether something was drawn as a placeholder, its on-demand code not being here yet. */
  get waitsForCode(): boolean {
    return !this.disposed && this.module.onDemandWanted()
  }

  /**
   * Whether everything drawn so far was drawn whole. If not, loads the on-demand module (and the
   * math font if needed), clears caches, and returns false so the caller redraws (for previews).
   */
  async drewWhole(): Promise<boolean> {
    if (!this.waitsForCode) {
      if (this.commandsHere && !this.sawOnDemand) {
        this.onDemandArrived()
        return false
      }
      return true
    }
    try {
      await loadOnDemand('slides', this.module)
      if (!this.disposed && this.doc.hasMath()) await giveMathFont(this.module)
    } catch (err) {
      throw new Error('Something in this presentation couldn’t be drawn. Check your connection and try again.', { cause: err })
    }
    this.onDemandArrived()
    return false
  }

  /**
   * Runs `draw` inside `withFonts` and guarantees the captured output contains no on-demand
   * placeholders or missing-math-font equations, even if `office_slides_on_demand.wasm` arrives
   * mid-flight during font loading or an inspector query set the global wanted flag.
   */
  async drawWhole<T>(draw: () => T, { outlines = false } = {}): Promise<T> {
    let incomplete = false
    let needMathFont = false
    const capture = () => {
      if (this.commandsHere && !this.sawOnDemand) this.onDemandArrived()
      this.module.resetDrawFallback()
      const out = draw()
      incomplete = this.doc.hadDrawFallback()
      needMathFont = this.module.mathFontWanted() && !this.module.hasMathFont()
      return out
    }
    let result = await this.withFonts(capture)
    for (let tries = 0; tries < 2 && (incomplete || needMathFont); tries++) {
      try {
        if (!this.commandsHere) await loadOnDemand('slides', this.module)
        if (!this.disposed && !this.module.hasMathFont() && (this.doc.hasMath() || needMathFont || this.module.mathFontWanted())) {
          await giveMathFont(this.module)
          if (!this.disposed) this.doc.onDemandReady()
        }
      } catch (err) {
        throw new Error('Something in this presentation couldn’t be drawn. Check your connection and try again.', { cause: err })
      }
      if (this.disposed) throw new Error('The document closed.')
      this.onDemandArrived()
      if (outlines) await this.outlined()
      if (this.disposed) throw new Error('The document closed.')
      result = await this.withFonts(capture)
    }
    if (incomplete || needMathFont) {
      throw new Error('Something in this presentation couldn’t be drawn. Check your connection and try again.')
    }
    return result
  }

  private readonly onDemandArrived = () => {
    if (this.disposed || this.sawOnDemand) return
    this.sawOnDemand = true
    this.relay(() => {
      this.doc.onDemandReady()
      this.inspectedChart = undefined
      this.animated.clear()
      this.slidesJson = ''
      this.elementsJson = ''
      this.elementsActive = -1
      this.clearQueryCaches()
      this.redraw()
      this.refresh()
    })
  }

  preloadThemes(): void {
    for (const name of this.themes) {
      if (name !== 'Default') void fetchThemeBytes(name).catch(() => {})
    }
  }

  /** Adds a plain master with its layouts, and shows it. */
  async newMaster(): Promise<void> {
    const [bytes] = await Promise.all([fetchThemeBytes('Standard'), this.loadCommands()])
    if (this.disposed) return
    this.doc.newMaster(bytes)
    this.refresh()
  }

  /** Pastes shapes from `copyFrames`, or says why they can't be. */
  async pasteFrames(json: string) {
    if (!this.commandsHere && /"charts":\{|"animations":\[.|"clips":\[./.test(json)) {
      await this.loadCommands()
      if (this.disposed) return
    }
    if (this.run<boolean>({ cmd: 'pasteFrames', json })) return
    const { showError } = await import('../../lib/platform')
    await showError('A chart from another presentation can’t be pasted while you’re sharing this one.', 'Couldn’t paste')
  }

  /** Puts copied slides (./slideClipboard) after the one at `after`, or says why it can't. Returns how many there are. */
  async pasteSlides(bytes: Uint8Array | 'gone', after: number): Promise<number> {
    if (bytes !== 'gone' && !this.commandsHere) {
      try {
        await this.loadCommands()
      } catch {
        const { showError } = await import('../../lib/platform')
        await showError('Check your connection and try once more.', 'Couldn’t paste the slides')
        return 0
      }
      if (this.disposed) return 0
    }
    const count = bytes === 'gone' ? undefined : this.doc.pasteSlides(bytes, after)
    this.refresh()
    if (count) return count
    const { showError } = await import('../../lib/platform')
    await showError(bytes === 'gone' ? 'They’re too big to keep once their presentation is closed. Open it and copy them again.' : 'Copy them again and try once more.', 'Couldn’t paste the slides')
    return 0
  }

  copyFormat() {
    return this.run<string | null>({ cmd: 'copyFormat' })
  }

  paintFormat(look: string, elsewhere: boolean) {
    return this.run<boolean>({ cmd: 'paintFormat', look, elsewhere })
  }

  /** Runs a command; returns its result. */
  run<T = unknown>(cmd: Record<string, unknown> & { cmd: string }): T {
    if (cmd.cmd === 'insertText' && typeof cmd.text === 'string') {
      this.doc.insertText(cmd.text)
      this.refresh('insertText')
      this.ran('insertText', null)
      return null as T
    }
    if (cmd.cmd === 'moveCaret') {
      this.doc.moveCaret(String(cmd.to), Boolean(cmd.extend))
      this.refresh('moveCaret')
      this.ran('moveCaret', null)
      return null as T
    }
    if (cmd.cmd === 'backspace') {
      this.doc.backspace(Boolean(cmd.word))
      this.refresh('backspace')
      this.ran('backspace', null)
      return null as T
    }
    if (cmd.cmd === 'deleteText') {
      this.doc.deleteText(Boolean(cmd.word))
      this.refresh('deleteText')
      this.ran('deleteText', null)
      return null as T
    }
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    this.refresh(cmd.cmd)
    this.ran(cmd.cmd, out)
    return out
  }

  applyTheme(name: string): boolean | Promise<boolean> {
    // The last choice wins: a theme still downloading doesn't apply after a later pick.
    const choice = ++this.themeChoice
    if (name === 'Default') {
      if (this.commandsHere) return this.run<boolean>({ cmd: 'applyTheme', name })
      return this.loadCommands().then(() => {
        if (this.disposed || choice !== this.themeChoice) return false
        return this.run<boolean>({ cmd: 'applyTheme', name })
      })
    }
    const cached = themeBytesCache.get(name)
    if (cached && this.commandsHere) {
      setBounded(themeBytesCache, name, cached, MAX_THEME_CACHE)
      const applied = this.doc.applyThemeBytes(name, cached)
      this.refresh()
      return applied
    }
    return Promise.all([cached ? Promise.resolve(cached) : fetchThemeBytes(name), this.loadCommands()]).then(([bytes]) => {
      if (this.disposed || choice !== this.themeChoice) return false
      const applied = this.doc.applyThemeBytes(name, bytes)
      this.refresh()
      return applied
    })
  }

  refresh(cmd?: string) {
    if (this.disposed) return
    const [tVer, lVer, sVer, eVer, rVer] = JSON.parse(this.doc.versions()) as [number, number, number, number, number]
    const [ptVer, plVer, psVer, peVer, prVer] = this.lastVersions
    const prevEditing = this.state.editing
    const prevActive = this.state.active
    const prevHadCaret = !!prevEditing && this.state.text?.caret != null
    if (tVer !== ptVer) {
      this.inspectedChart = undefined
      this.themeColorsCache.clear()
      this.themeAtCache.clear()
      this.backgroundCache.clear()
      Object.assign(this, JSON.parse(this.doc.setup()) as Setup)
      const theme = this.doc.theme()
      if (theme !== this.themeJson) {
        this.themeJson = theme
        this.theme = JSON.parse(theme)
      }
    }
    if (lVer !== plVer) {
      this.themeColorsCache.clear()
      this.themeAtCache.clear()
      this.backgroundCache.clear()
      const layouts = this.doc.layouts()
      if (layouts !== this.layoutsJson) {
        this.layoutsJson = layouts
        this.layouts = JSON.parse(layouts)
      }
    }
    // Which slides are on them too.
    if (lVer !== plVer || (sVer !== psVer && this.designs.length > 0)) {
      const designs = this.doc.designs()
      if (designs !== this.designsJson) {
        this.designsJson = designs
        this.designs = JSON.parse(designs)
        this.slidesVersion++
      }
    }
    if (sVer !== psVer) {
      const sections = this.doc.sections()
      if (sections !== this.sectionsJson) {
        this.sectionsJson = sections
        this.sections = JSON.parse(sections)
        this.slidesVersion++
      }
      const slides = this.doc.slides()
      if (slides !== this.slidesJson) {
        this.slidesJson = slides
        this.slides = JSON.parse(slides)
        this.slidesVersion++
        if (this.drawn.size > 0) {
          const live = new Set([...this.slides, ...this.designs].map((s) => s.id))
          for (const id of this.drawn.keys()) {
            if (!live.has(id)) this.drawn.delete(id)
          }
        }
      }
    } else if (rVer !== prVer) {
      const revs = this.doc.slideRevisions()
      if (revs.length === this.slides.length) {
        let next: SlideInfo[] | null = null
        for (let i = 0; i < revs.length; i++) {
          if (this.slides[i].revision !== revs[i]) {
            if (!next) next = this.slides.slice()
            next[i] = { ...this.slides[i], revision: revs[i] }
          }
        }
        if (next) {
          this.slides = next
          this.slidesJson = ''
          this.slidesVersion++
        }
      } else {
        const slides = this.doc.slides()
        this.slidesJson = slides
        this.slides = JSON.parse(slides)
        this.slidesVersion++
      }
    }
    this.state = JSON.parse(this.doc.state())
    if (!cmd || !PURE_TEXT_CMDS.has(cmd) || tVer !== ptVer || lVer !== plVer) {
      this.looksVer++
    }
    const sameCaret = prevHadCaret && this.state.editing === prevEditing && this.state.active === prevActive && this.state.text?.caret != null
    if (!(cmd === 'insertText' && sameCaret)) {
      this.textVer++
    }
    if (!((cmd === 'insertText' || cmd === 'backspace' || cmd === 'deleteText') && sameCaret)) {
      this.cellsVer++
    }
    if (eVer !== peVer) {
      if (this.elements.length > 0 && this.elementsActive === this.state.active) {
        const patchJson = this.doc.elementsPatch(this.state.active)
        if (patchJson !== undefined) {
          const patch = JSON.parse(patchJson) as [number, Element][]
          if (patch.length > 0) {
            const next = this.elements.slice()
            for (const [pos, el] of patch) next[pos] = el
            this.elements = next
            this.elementsJson = ''
          }
        } else {
          const elements = this.doc.elements(this.state.active)
          if (elements !== this.elementsJson) {
            this.elementsJson = elements
            this.elements = JSON.parse(elements)
          }
        }
      } else {
        const elements = this.doc.elements(this.state.active)
        if (elements !== this.elementsJson) {
          this.elementsJson = elements
          this.elements = JSON.parse(elements)
        }
        this.elementsActive = this.state.active
      }
    }
    this.lastVersions = [tVer, lVer, sVer, eVer, rVer]
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    this.notify(true)
  }

  /** The slide, layout or master at an index. */
  slideAt(index: number): SlideInfo | DesignInfo | undefined {
    return index < DESIGNS ? this.slides[index] : this.designs[index - DESIGNS]
  }

  /** The theme's color swatches for `index` as JSON, cached per `(index, layout, themeVer, layoutsVer)`. */
  themeColorsJson(index = this.state.active): string {
    if (this.disposed) return '[]'
    const slide = this.slideAt(index)
    const layout = slide && 'layout' in slide ? (slide.layout ?? '') : ''
    const key = `${index}:${layout}:${this.lastVersions[0]}:${this.lastVersions[1]}`
    const hit = this.themeColorsCache.get(key)
    if (hit !== undefined) return hit
    const json = this.doc.themeColors(index)
    setBounded(this.themeColorsCache, key, json)
    return json
  }

  /** The theme what's at `index` is on, as JSON, cached per `(index, layout, themeVer, layoutsVer)`. */
  themeAtJson(index: number): string {
    if (this.disposed || !this.slideAt(index)) return ''
    return this.readThemeAt(index).json
  }

  /** The theme what's at an index is on. */
  themeAt(index: number): SlidesEngine['theme'] {
    return this.readThemeAt(index).value
  }

  private readThemeAt(index: number): { json: string; value: SlidesEngine['theme'] } {
    const slide = this.slideAt(index)
    const layout = slide && 'layout' in slide ? (slide.layout ?? '') : ''
    const key = `${index}:${layout}:${this.lastVersions[0]}:${this.lastVersions[1]}`
    const hit = this.themeAtCache.get(key)
    if (hit) return hit
    const json = this.doc.themeAt(index)
    const entry = { json, value: JSON.parse(json) as SlidesEngine['theme'] }
    setBounded(this.themeAtCache, key, entry)
    return entry
  }

  /** Whether a layout or master is shown, and not a slide. */
  get onDesigns() {
    return this.state.active >= DESIGNS
  }

  /** What a slide, layout or master shows behind everything. */
  background(index: number): Behind {
    if (this.disposed) return { own: false, color: null, fill: null, master: true }
    const slide = this.slideAt(index)
    const key = `${index}:${slide?.revision ?? -1}:${this.lastVersions[0]}:${this.lastVersions[1]}:${this.commandsHere ? 1 : 0}`
    const hit = this.backgroundCache.get(key)
    if (hit) return hit
    const json = this.doc.background(index)
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    const value = (JSON.parse(json) as Behind | null) ?? { own: false, color: null, fill: null, master: true }
    if (this.commandsHere || !this.module.onDemandWanted()) setBounded(this.backgroundCache, key, value)
    return value
  }

  /** The fill, line and effects of what's selected, as JSON: a new string only when they change. */
  looksJson(): string {
    if (this.disposed || !this.state.frames.length) return ''
    const key = `${this.state.active}:${this.state.frames.join(',')}:${this.looksVer}:${this.commandsHere ? 1 : 0}`
    if (this.looksCache?.key === key) return this.looksCache.json
    const json = this.doc.selectedLooks()
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    if (this.commandsHere) this.looksCache = { key, json }
    return json
  }

  /** The selected text formatting as JSON, cached across plain typing with a collapsed caret. */
  selectedTextJson(): string {
    if (this.disposed || (!this.state.frames.length && !this.state.editing)) return 'null'
    const key = `${this.state.active}:${this.state.editing ?? ''}:${this.state.frames.join(',')}:${this.textVer}`
    if (this.selectedTextCache?.key === key) return this.selectedTextCache.json
    const json = this.doc.selectedText()
    this.selectedTextCache = { key, json }
    return json
  }

  /** The selected table cells' look as JSON, cached across plain typing inside the same cell. */
  tableCellsJson(): string {
    if (this.disposed || !this.state.frames.length) return 'null'
    const key = `${this.state.active}:${this.state.editing ?? ''}:${this.state.frames.join(',')}:${this.cellsVer}:${this.commandsHere ? 1 : 0}`
    if (this.tableCellsCache?.key === key) return this.tableCellsCache.json
    const json = this.doc.tableCells()
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    if (this.commandsHere) this.tableCellsCache = { key, json }
    return json
  }

  get looks(): Looks | null {
    const json = this.looksJson()
    return json ? (JSON.parse(json) as Looks) : null
  }

  private animated = new Map<string, { revision: number; list: AnimationSequence[] }>()

  /** A slide's animations: the slide's own clicks' first, then each shape's. */
  animations(index: number): AnimationSequence[] {
    const slide = this.slides[index]
    if (!slide?.animated || this.disposed) return NO_ANIMATIONS
    const hit = this.animated.get(slide.id)
    if (hit?.revision === slide.revision) return hit.list
    const list = JSON.parse(this.doc.animations(index)) as AnimationSequence[]
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    if (!this.commandsHere) return list
    // The same ones stay the same objects, so what's playing isn't started again.
    const same = hit && JSON.stringify(hit.list) === JSON.stringify(list) ? hit.list : list
    if (this.animated.size >= 32) this.animated.delete(this.animated.keys().next().value!)
    this.animated.set(slide.id, { revision: slide.revision, list: same })
    return same
  }

  /** Changes a slide's animations. Answers where those it was about are now, or why it can't. */
  animate(index: number, op: AnimationOp): { places?: EffectPlace[]; error?: string } {
    return this.run({ cmd: 'animate', index, op })
  }

  /** Changes a slide's comments, or says why it can't. */
  comment(index: number, op: SlideCommentOp): string | null {
    // PowerPoint's ids and times.
    const made = op.do === 'add' || op.do === 'reply' ? { id: `{${crypto.randomUUID().toUpperCase()}}`, date: new Date().toISOString() } : {}
    return this.run<{ error?: string } | null>({ cmd: 'comment', index, op: { ...op, ...made } })?.error ?? null
  }

  /** What a comment added now would be on. */
  commentTarget(): CommentTarget {
    return JSON.parse(this.doc.commentTarget()) as CommentTarget
  }

  /** Where the words with comments on the active slide are. */
  commentedWords(): (Box & { rects: [comment: number, x: number, y: number, w: number, h: number][] })[] {
    return JSON.parse(this.doc.commentedWords())
  }

  /** What the selected shape would be with one of its handles dragged to a point on the slide. */
  adjusting(handle: number, x: number, y: number): Adjusting | null {
    return JSON.parse(this.doc.adjusting(handle, x, y)) as Adjusting | null
  }

  /** What lines can be attached to on the slide shown, from the back. */
  lineSites(): LineSites[] {
    return JSON.parse(this.doc.lineSites())
  }

  /** What a line would be with its start (0) or end (1) at a point on the slide, or attached to one of a shape's sites. */
  lineDragged(id: string, side: 0 | 1, x: number, y: number, to: [shape: string, site: number] | null): LinePreview | null {
    const out = JSON.parse(this.doc.lineDragged(Number(id), side, x, y, to ? Number(to[0]) : undefined, to?.[1]))
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    return out
  }

  /** The attached lines that go along when objects are moved, as they'd be. */
  linesFollowing(ids: string[], dx: number, dy: number): LinePreview[] {
    if (!this.elements.some((el) => el.attached)) return []
    const out = JSON.parse(this.doc.linesFollowing(JSON.stringify(ids.map(Number)), dx, dy))
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    return out
  }

  /** Keep only the last chart the inspector requested. */
  chartInfo(slide: number, id: number): ChartInfo | null {
    const revision = this.slideAt(slide)?.revision
    if (this.disposed || revision == null) return null
    const theme = this.lastVersions[0]
    const hit = this.inspectedChart
    if (hit && hit.slide === slide && hit.id === id && hit.revision === revision && hit.theme === theme) return hit.info
    const info = JSON.parse(this.doc.chartInfo(slide, id)) as ChartInfo | null
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    if (this.commandsHere) this.inspectedChart = { slide, id, revision, theme, info }
    return info
  }

  /** A slide drawn, as HTML in slide pixels; kept until the slide changes. */
  html(index: number): string {
    const info = this.slideAt(index)
    if (!info) return ''
    const hit = this.drawn.get(info.id)
    if (hit && hit.revision === info.revision) {
      this.drawn.delete(info.id)
      this.drawn.set(info.id, hit)
      return hit.html
    }
    const mediaIds = new Set<string>()
    const html = this.media.renderPinned((peek) =>
      this.doc.paintHtml(index, this.styles.prefix, (id: string) => {
        mediaIds.add(id)
        return peek(id)
      }),
    )
    const newStyles = this.doc.takeNewStyles()
    if (newStyles) this.styles.add(JSON.parse(newStyles))
    this.mathFontIfWanted()
    if (this.drawn.size >= MAX_DRAWN_SLIDES) {
      const oldest = this.drawn.keys().next().value
      if (oldest !== undefined) this.drawn.delete(oldest)
    }
    this.drawn.set(info.id, { revision: info.revision, html, mediaIds })
    return html
  }

  /**
   * Has the photos of a slide that's likely to be next ready, if it has been drawn (its thumbnail
   * has), for `pixels` screen pixels per slide pixel: the editor's, unless it's for a slideshow.
   */
  preparePhotos(index: number, pixels = this.photos.editorPixels) {
    const info = this.slideAt(index)
    const hit = info && this.drawn.get(info.id)
    if (hit && hit.revision === info.revision) this.photos.prepare(hit.html, pixels)
  }

  /**
   * A slide as the screen shows it: with a dark page (pageColors.ts), a slide on white or a light
   * fill is drawn in its colors, and `paper` is its real background; a dark slide or one on a picture stays as it
   * is. Kept with the slide's HTML. Presenting and printing use `html`, the real colors.
   */
  screenHtml(index: number): ScreenSlide {
    const html = this.html(index)
    const dark = darkPage()
    if (!dark) return { html, paper: null }
    const info = this.slideAt(index)
    const hit = info && this.drawn.get(info.id)
    if (hit?.screen && hit.screen.key === dark.key && hit.screen.from === html) return hit.screen
    const paper = slidePaper(html)
    const screen = { key: dark.key, from: html, html: paper ? darkHtml(html, dark, 'ink', (id) => (hit?.mediaIds.add(id), this.media.beside(id))) : html, paper }
    if (hit) hit.screen = screen
    return screen
  }

  /** Builds HTML from an already-painted display list and stores it in the slide cache. */
  cacheHtml(index: number, items: PaintItem[], expected?: { id: string; revision: number }): string {
    const info = this.slideAt(index)
    const mediaIds = new Set<string>()
    const html = this.media.withPinned(() =>
      itemsHtml(items, this.styles, (id) => {
        mediaIds.add(id)
        return this.media.url(id)
      }),
    )
    if (info && (!expected || (info.id === expected.id && info.revision === expected.revision))) {
      if (this.drawn.size >= MAX_DRAWN_SLIDES) {
        const oldest = this.drawn.keys().next().value
        if (oldest !== undefined) this.drawn.delete(oldest)
      }
      this.drawn.set(info.id, { revision: info.revision, html, mediaIds })
    }
    return html
  }

  /** A slide's display list, with its styles in the style sheet: for drawing it elsewhere. */
  paintItems(index: number, standalone = false): PaintItem[] {
    const p = JSON.parse(this.doc.paint(index, standalone)) as { items: PaintItem[]; styles: import('../paint').PaintStyle[] }
    this.styles.add(p.styles)
    this.mathFontIfWanted()
    return p.items
  }

  private async giveOutlines(wanted: string) {
    // Without an answer the text stays flat.
    const outlines = await import('./wordart').then((m) => m.textOutlines(wanted)).catch(() => '[]')
    if (!this.disposed) this.doc.giveOutlines(wanted, outlines)
  }

  /**
   * WordArt was drawn flat for want of its letters' outlines (typed, pasted): get them and redraw.
   * `all` gets them for slides not drawn yet too.
   */
  private outlinesIfWanted(all = false) {
    if (this.outlining || this.disposed) return
    const wanted = this.doc.takeWantedOutlines(all)
    if (!wanted) return
    // Not for every letter typed. It shows flat while it's edited anyway.
    const typed = this.state.editing && !all ? new Promise((done) => setTimeout(done, 150)) : null
    this.outlining = Promise.resolve(typed)
      .then(() => this.giveOutlines(wanted))
      .then(() => {
        this.outlining = null
        // While other text is edited too. What's drawn asks for the letters typed since.
        if (!this.disposed) this.redraw()
      })
  }

  /** Resolves once all the deck's WordArt has its letters' outlines, or null when it has: for drawing it once. */
  outlined(): Promise<void> | null {
    this.outlinesIfWanted(true)
    return this.outlining && this.outlining.then(() => this.outlined() ?? undefined)
  }

  /** An equation was drawn without the math font (pasted, from a collaborator): send it and redraw. */
  private mathFontIfWanted() {
    this.outlinesIfWanted()
    sendOnDemandIfWanted('slides', this.module, this.onDemandArrived)
    if (this.module.hasOnDemand()) sendMathFontIfWanted(this.module, this.mathFontArrived)
  }

  /** Draws the slides again once the math font arrives. */
  private readonly mathFontArrived = () => {
    if (!this.disposed) this.redraw()
  }

  private redraw() {
    this.drawn.clear()
    this.paintVersion++
    this.mediaVersion++
    for (const f of this.mediaListeners) f()
    this.notify()
  }

  insertLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][], name: string): string {
    const id = this.doc.insertLinkedTable(tag, JSON.stringify(rows), name)
    this.refresh()
    return id
  }

  updateLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][]): boolean {
    return this.refreshIf(this.doc.updateLinkedTable(tag, JSON.stringify(rows)))
  }

  insertLinkedImage(tag: string, bytes: Uint8Array, contentType: string, width: number, height: number, name: string): string {
    const id = this.doc.insertLinkedImage(tag, bytes, contentType, width, height, name)
    this.refresh()
    return id
  }

  updateLinkedImage(tag: string, bytes: Uint8Array, contentType: string): boolean {
    return this.refreshIf(this.doc.updateLinkedImage(tag, bytes, contentType))
  }

  /**
   * Puts `bytes` in place of the picture `media` as one undoable change. `reshape`: the new height
   * over width when the picture's shape changed. The new media id, or null if the picture is gone.
   */
  replaceMedia(media: string, bytes: Uint8Array, contentType: string, reshape?: number): string | null {
    return this.refreshIf(this.doc.replaceMedia(media, bytes, contentType, reshape ?? 0) ?? null)
  }

  clearLinkTag(tag: string): boolean {
    return this.refreshIf(this.doc.clearLinkTag(tag))
  }

  linkedTags(): { slide: number; frameId: string; tag: string }[] {
    return JSON.parse(this.doc.linkedTags()) as { slide: number; frameId: string; tag: string }[]
  }

  insertMath(tag: string, ommlXml: string, fallbackText: string, width: number, height: number): string {
    const id = this.doc.insertMath(tag, ommlXml, fallbackText, width, height)
    if (id && id !== '0') this.refresh()
    return id
  }

  updateMath(id: number, tag: string, ommlXml: string, fallbackText: string, width: number, height: number): boolean {
    return this.refreshIf(this.doc.updateMath(id, tag, ommlXml, fallbackText, width, height))
  }

  /** Where this copy is, for the others while shared (collab/session.ts). */
  presence(): string {
    return this.doc.collabPresence()
  }

  /** Where someone else is on the slide shown, from their `presence`. */
  remoteOverlay(at: unknown): { boxes: Box[]; text?: TextOverlay } {
    return (JSON.parse(this.doc.remoteOverlay(JSON.stringify(at))) as { boxes: Box[]; text?: TextOverlay } | null) ?? { boxes: [] }
  }
}
