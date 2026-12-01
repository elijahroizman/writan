// A presentation open in the engine: the WebAssembly document, its slides and their drawings
// (kept per slide until the slide changes), the selection, and what the inspector reads.

import { host, onFontsChanged } from '../host'
import { expectKind, holdEngine, loadEngine } from '../load'
import type { PaintItem } from '../paint'
import { itemsHtml, MediaCache, StyleSheet } from '../paint'
import { BASE_FONTS } from '../preload'
import { isLegacyPpt, legacyPptToPptx } from '../ppt/load'
import { preloadFonts } from '../host'
import { LATEX_MATH_PREFIX } from '../../math/latexTag'
import { renderLazyLatexTag } from '../../math/lazyLatex'
import type { SlidesDoc } from '../wasm/office_wasm'

export interface Transition {
  kind: string
  direction?: string
  durationMs?: number
  onClick: boolean
  afterMs?: number
}

/** One animation effect on a frame, as PowerPoint names it. */
export interface Effect {
  frame: number
  /** `entr`, `exit`, `emph` or `path`. */
  class: string
  /** 1 Appear, 2 Fly, 10 Fade, 22 Wipe… */
  preset: number
  subtype: number
  delayMs: number
  durationMs: number
  /** The paragraph of the frame's text it animates, when the text builds a paragraph at a time. */
  paragraph?: number
}

/** What one click plays; `auto` steps play by themselves after the one before. */
export interface AnimationStep {
  auto: boolean
  effects: Effect[]
  /** The frame whose click starts it, for an interactive sequence. */
  trigger?: number
}

export interface SlideInfo {
  id: string
  hidden: boolean
  layout: string | null
  layoutName: string | null
  notes: string
  transition?: Transition
  animations?: AnimationStep[]
  triggeredAnimations?: AnimationStep[]
  revision: number
  showMasterShapes: boolean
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
}

/** A frame on a slide, as the inspector reads it. Positions in slide pixels. */
export interface Element {
  id: string
  type: 'text' | 'shape' | 'connector' | 'image' | 'table' | 'group' | 'other'
  name: string
  linkTag?: string
  mathTag?: string
  x: number
  y: number
  width: number
  height: number
  rotation: number
  flipHorizontal: boolean
  flipVertical: boolean
  link?: { url?: string; anchor?: string; tooltip?: string }
  textStyle?: TextLook
  shapeStyle?: ShapeLook
  table?: { rows: number; columns: number; header: boolean; banded: boolean; style: string | null; textStyle?: TextLook }
  text: string
  placeholder?: string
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
  text: TextOverlay | null
  restack: string[]
}

let sheets = 0
const themeBytesCache = new Map<string, Uint8Array>()
const themeLoads = new Map<string, Promise<Uint8Array>>()
const MAX_DRAWN_SLIDES = 64
// The built-in themes are files beside the engine, not inside it: the WASM stays 170 KB smaller
// and a theme downloads only when someone picks it. One copy, in the crate its tests read.
const THEME_URLS = import.meta.glob<string>('../../../crates/office-slides/assets/themes/*.pptx', { query: '?url', import: 'default', eager: true })

function fetchThemeBytes(name: string): Promise<Uint8Array> {
  const cached = themeBytesCache.get(name)
  if (cached) return Promise.resolve(cached)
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
        themeBytesCache.set(name, bytes)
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

export class SlidesEngine {
  /** Set while the document is shared (collab/session.ts): hears about every change, to send it. */
  collab: { changed(): void } | null = null
  readonly doc: SlidesDoc
  readonly styles: StyleSheet
  readonly media: MediaCache
  width = 1280
  height = 720
  slides: SlideInfo[] = []
  layouts: LayoutInfo[] = []
  theme: { name: string; heading: string; body: string; colors: Record<string, string> }
  readonly themes: string[]
  state: DeckState = { active: 0, frames: [], editing: null, canUndo: false, canRedo: false, dirty: false, boxes: [], text: null, restack: [] }
  /** The active slide's frames. */
  elements: Element[] = []
  tick = 0
  /** Bumped when the slide list's JSON changes (content, notes, transitions, order). */
  slidesVersion = 0
  /** The JSON the slides and elements were last parsed from: unchanged ones keep their objects. */
  private slidesJson = ''
  private elementsJson = ''
  private layoutsJson = ''
  private themeJson = ''
  private lastVersions = [-1, -1, -1, -1]
  private drawn = new Map<string, { revision: number; html: string }>()
  private listeners = new Set<() => void>()
  private stopFonts: () => void
  private disposed = false

  private themeChoice = 0
  /** Goes up when a picture arrives after the slides were drawn (an equation, a converted metafile), so they draw again. */
  mediaVersion = 0

  private release: () => void

  private constructor(doc: SlidesDoc, release: () => void) {
    this.doc = doc
    this.release = release
    this.styles = new StyleSheet(`p${++sheets}s`)
    const late = () => {
      if (this.disposed) return
      this.drawn.clear()
      this.mediaVersion++
      this.tick++
      for (const f of this.listeners) f()
    }
    this.media = new MediaCache((id) => {
      if (id.startsWith(LATEX_MATH_PREFIX)) return renderLazyLatexTag(id, late)
      const bytes = this.doc.media(id)
      return bytes ? { bytes, type: this.doc.mediaType(id) ?? 'image/png' } : null
    }, late)
    const size = JSON.parse(doc.size()) as { width: number; height: number }
    this.width = size.width
    this.height = size.height
    this.themeJson = doc.theme()
    this.theme = JSON.parse(this.themeJson)
    this.themes = JSON.parse(doc.themes())
    this.stopFonts = onFontsChanged(() => {
      if (this.disposed) return
      this.styles.remeasure()
      this.doc.fontsChanged()
      this.drawn.clear()
      this.refresh()
    })
  }

  /** Opens a PowerPoint file, or a new deck for `null`. */
  static async open(bytes: Uint8Array | null): Promise<SlidesEngine> {
    const release = holdEngine()
    let e: SlidesEngine | undefined
    try {
      const engineReady = loadEngine()
      expectKind(bytes, 'slides')
      if (bytes && isLegacyPpt(bytes)) bytes = await legacyPptToPptx(bytes)
      const engine = await engineReady
      await preloadFonts(BASE_FONTS)
      const doc = new engine.SlidesDoc(bytes ?? new Uint8Array(), host)
      e = new SlidesEngine(doc, release)
      e.refresh()
      e.preloadThemes()
      return e
    } catch (err) {
      // A wrapper that failed its first layout still listens for fonts; dispose releases it.
      try {
        e?.dispose()
      } finally {
        release()
      }
      throw err
    }
  }

  preloadThemes(): void {
    for (const name of this.themes) {
      if (name !== 'Default') void fetchThemeBytes(name).catch(() => {})
    }
  }

  subscribe = (f: () => void) => {
    this.listeners.add(f)
    return () => {
      this.listeners.delete(f)
    }
  }

  getTick = () => this.tick

  /** Runs a command; returns its result. */
  run<T = unknown>(cmd: Record<string, unknown> & { cmd: string }): T {
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    this.refresh()
    return out
  }

  applyTheme(name: string): boolean | Promise<boolean> {
    // The last choice wins: a theme still downloading doesn't apply after a later pick.
    const choice = ++this.themeChoice
    if (name === 'Default') {
      return this.run<boolean>({ cmd: 'applyTheme', name })
    }
    const cached = themeBytesCache.get(name)
    if (cached) {
      const applied = this.doc.applyThemeBytes(name, cached)
      this.refresh()
      return applied
    }
    return fetchThemeBytes(name).then((bytes) => {
      if (this.disposed || choice !== this.themeChoice) return false
      const applied = this.doc.applyThemeBytes(name, bytes)
      this.refresh()
      return applied
    })
  }

  refresh() {
    if (this.disposed) return
    const [tVer, lVer, sVer, eVer] = JSON.parse(this.doc.versions()) as [number, number, number, number]
    const [ptVer, plVer, psVer, peVer] = this.lastVersions
    if (tVer !== ptVer) {
      const theme = this.doc.theme()
      if (theme !== this.themeJson) {
        this.themeJson = theme
        this.theme = JSON.parse(theme)
      }
    }
    if (lVer !== plVer) {
      const layouts = this.doc.layouts()
      if (layouts !== this.layoutsJson) {
        this.layoutsJson = layouts
        this.layouts = JSON.parse(layouts)
      }
    }
    if (sVer !== psVer) {
      const slides = this.doc.slides()
      if (slides !== this.slidesJson) {
        this.slidesJson = slides
        this.slides = JSON.parse(slides)
        this.slidesVersion++
        if (this.drawn.size > 0) {
          const live = new Set(this.slides.map((s) => s.id))
          for (const id of this.drawn.keys()) {
            if (!live.has(id)) this.drawn.delete(id)
          }
        }
      }
    }
    this.state = JSON.parse(this.doc.state())
    if (eVer !== peVer) {
      const elements = this.doc.elements(this.state.active)
      if (elements !== this.elementsJson) {
        this.elementsJson = elements
        this.elements = JSON.parse(elements)
      }
    }
    this.lastVersions = [tVer, lVer, sVer, eVer]
    this.tick++
    for (const f of this.listeners) f()
    this.collab?.changed()
  }

  /** A slide drawn, as HTML in slide pixels; kept until the slide changes. */
  html(index: number): string {
    const info = this.slides[index]
    if (!info) return ''
    const hit = this.drawn.get(info.id)
    if (hit && hit.revision === info.revision) {
      this.drawn.delete(info.id)
      this.drawn.set(info.id, hit)
      return hit.html
    }
    const p = JSON.parse(this.doc.paint(index)) as { items: PaintItem[]; styles: import('../paint').PaintStyle[] }
    this.styles.add(p.styles)
    const html = itemsHtml(p.items, this.styles, this.media.url)
    if (this.drawn.size >= MAX_DRAWN_SLIDES) {
      const oldest = this.drawn.keys().next().value
      if (oldest !== undefined) this.drawn.delete(oldest)
    }
    this.drawn.set(info.id, { revision: info.revision, html })
    return html
  }

  /** A slide's display list, with its styles in the style sheet: for drawing it elsewhere. */
  paintItems(index: number): PaintItem[] {
    const p = JSON.parse(this.doc.paint(index)) as { items: PaintItem[]; styles: import('../paint').PaintStyle[] }
    this.styles.add(p.styles)
    return p.items
  }

  insertLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][], name: string): string {
    const id = this.doc.insertLinkedTable(tag, JSON.stringify(rows), name)
    this.refresh()
    return id
  }

  updateLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][]): boolean {
    const ok = this.doc.updateLinkedTable(tag, JSON.stringify(rows))
    if (ok) this.refresh()
    return ok
  }

  insertLinkedImage(tag: string, bytes: Uint8Array, contentType: string, width: number, height: number, name: string): string {
    const id = this.doc.insertLinkedImage(tag, bytes, contentType, width, height, name)
    this.refresh()
    return id
  }

  updateLinkedImage(tag: string, bytes: Uint8Array, contentType: string): boolean {
    const ok = this.doc.updateLinkedImage(tag, bytes, contentType)
    if (ok) this.refresh()
    return ok
  }

  clearLinkTag(tag: string): boolean {
    const ok = this.doc.clearLinkTag(tag)
    if (ok) this.refresh()
    return ok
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
    const ok = this.doc.updateMath(id, tag, ommlXml, fallbackText, width, height)
    if (ok) this.refresh()
    return ok
  }

  /** Where this copy is, for the others while shared (collab/session.ts). */
  presence(): string {
    return this.doc.collabPresence()
  }

  /** Where someone else is on the slide shown, from their `presence`. */
  remoteOverlay(at: unknown): { boxes: Box[]; text?: TextOverlay } {
    return (JSON.parse(this.doc.remoteOverlay(JSON.stringify(at))) as { boxes: Box[]; text?: TextOverlay } | null) ?? { boxes: [] }
  }

  save(): Uint8Array {
    return this.doc.save()
  }

  dispose() {
    this.disposed = true
    this.stopFonts()
    this.styles.dispose()
    this.media.dispose()
    this.listeners.clear()
    try {
      this.doc.free()
    } finally {
      this.release()
    }
  }
}
