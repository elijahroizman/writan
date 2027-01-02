import { replayLog } from '../../lib/replay'
import {
  ArrowDown,
  ArrowUp,
  BringToFront,
  ChevronLeft,
  ChevronRight,
  ClipboardPaste,
  Copy,
  Crop,
  EyeOff,
  FolderMinus,
  FolderPlus,
  Group,
  MoveDown,
  MoveUp,
  Pencil,
  Play,
  Plus,
  Scissors,
  SendToBack,
  Sigma,
  StickyNote,
  Trash2,
  Ungroup,
  History,
  MessageSquarePlus,
} from 'lucide-react'
import { lazy, memo, Suspense, useCallback, useEffect, useMemo, useRef, useState, type ComponentProps, type MutableRefObject } from 'react'
import { createRoot } from 'react-dom/client'
import type { EditorProps } from '../../App'
import type { Rect } from '../../components/CropOverlay'
import { CropOverlay } from '../../components/CropOverlay'
import { finishAltText } from '../AltText'
import { CanvasBar, FindBar, stepZoom, UndoRedoButtons, Workbench, ZoomControls, PageColorsButton } from '../../components/Workbench'
import type { MenuEntry } from '../../components/ui'
import { Button, CenterState, IconButton, PopoverMenu, Section } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { Element, SlideInfo } from '../../engine/slides/engine'
import { DESIGNS, SlidesEngine } from '../../engine/slides/engine'
import { slidesPdfSnapshot } from '../../engine/slides/pdf'
import { SlideCanvas, SLIDES_CLIPBOARD, toggleText } from '../../engine/slides/SlideCanvas'
import { copySlidesFromMenu, keepCut, keptSlides, slidesIn } from '../../engine/slides/slideClipboard'
import { editPicture } from '../../lib/editPicture'
import { pictureItems } from '../../lib/pictureMenu'
import { usePinchZoom } from '../../lib/pinch'
import { missingPicture, pasteFailed } from '../../lib/pastePicture'
import { usePictureDrops } from '../../lib/pictureDrops'
import { showDialog } from '../../lib/dialogs'
import * as platform from '../../lib/platform'
import { pastesPlain } from '../../lib/richText'
import { keysFor, withKeys } from '../../state/shortcuts'
import { useTabbedSidebars } from '../../state/settings'
import { SHORT_WINDOW, useTileFit } from '../../state/tileFit'
import { registerEditor, useWorkspace } from '../../state/workspace'
import { documentFailed, documentReady } from '../../lib/analytics/documents'
import { LinkExcelModal } from '../../links/LinkExcelModal'
import type { ExcelLink, LinkedDocumentTarget } from '../../links/excelLinks'
import { findOpenWorkbook, useExcelLinks } from '../../links/excelLinks'
const AnimationsOverlay = lazy(() => import('./animations/AnimationsOverlay').then((m) => ({ default: m.AnimationsOverlay })))
const LatexMathModal = lazy(() => import('../../math/LatexMathModal').then((m) => ({ default: m.LatexMathModal })))
const loadPresentMode = () => import('./PresentMode').then((m) => ({ default: m.PresentMode }))
const PresentMode = lazy(loadPresentMode)
const DesignStrip = lazy(() => import('./DesignStrip').then((m) => ({ default: m.DesignStrip })))
const VideoFrame = lazy(() => import('./VideoFrame').then((m) => ({ default: m.VideoFrame })))
const ClipPlayer = lazy(() => import('./ClipPlayer').then((m) => ({ default: m.ClipPlayer })))

import type { LatexMathSpec } from '../../math/latexTag'
import { encodeLatexTag, parseLatexTag } from '../../math/latexTag'
import { painterActions } from '../blocks'
import { keepTyped, MAX_CHANGE, useCollab } from '../../collab/state'
import type { Restack } from './arrange'
import { NOT_ANIMATING, type Animating } from './animations/rows'
import type { CommentActions, DraftComment } from './CommentsPanel'
import type { DesignStrip as DesignStripType } from './DesignStrip'
import { addMaster, canGroup, Inspector, masterCount, placeOfLayout, placeOfMaster } from './Inspector'

const TabbedInspector = lazy(() => import('./TabbedInspector').then((m) => ({ default: m.Inspector })))
import { loadImage } from './loadImage'
import { NotesPane } from './Notes'
import type { Audience } from './audience'
import { openAudience } from './audience'
import { follow } from './follow'
import type { PickMode } from './SlideStrip'
import { SlideStrip } from './SlideStrip'
import { NEW_SLIDE_TEMPLATES, templateLabel } from './templates'
import type { Deck } from './types'
import { parseVideoLink, videoPoster } from './video'
import './pptx.css'
import { showPartHistory } from '../../state/partHistory'
import { useShared } from '../../collab/useShared'

export default function PptxEditor({ tab, active }: EditorProps) {
  const [engine, setEngine] = useState<SlidesEngine | null>(null)
  const [error, setError] = useState<string | null>(null)
  useShared(tab.id, engine)
  useEffect(() => {
    let live = true
    let opened: SlidesEngine | null = null
    SlidesEngine.open(tab.bytes)
      .then((e) => {
        if (!live) return e.dispose()
        opened = e
        e.doc.recoveryStart()
        replayLog(e, tab)
        if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) Object.assign(window, { __slides: e })
        setEngine(e)
        documentReady(tab.id)
      })
      .catch((e) => {
        documentFailed(tab.id, 'parse')
        setError(String(e?.message ?? e))
      })
    return () => {
      live = false
      if (opened) {
        const w = window as unknown as Record<string, unknown>
        if (w.__slides === opened) delete w.__slides
        opened.dispose()
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab.loadId])
  if (error) {
    return (
      <CenterState title="Couldn’t open this presentation">
        <p className="muted">{error}</p>
      </CenterState>
    )
  }
  if (!engine) return <CenterState spinner />
  return <DeckEditor tab={tab} active={active} engine={engine} />
}

/** Something Find found: an object on a slide, or without an id its speaker notes. */
interface Match {
  slide: number
  /** That slide's id, as it can move meanwhile. */
  on?: string
  id: string | null
}

function endTextEditing(engine: SlidesEngine) {
  if (engine.state.editing) engine.run({ cmd: 'endEdit' })
}

function computeSelectedSlides(picked: readonly string[], slides: readonly SlideInfo[], activeIndex: number): number[] {
  const ids = new Set(picked)
  const out = slides.flatMap((s, i) => (ids.has(s.id) ? [i] : []))
  return out.includes(activeIndex) ? out : [activeIndex]
}

function croppable(el: Element | null, count: number) {
  return !!el && count === 1 && el.type === 'image' && !el.rotation && !el.flipHorizontal && !el.flipVertical
}

function DeckEditor({ tab, active, engine }: EditorProps & { engine: SlidesEngine }) {
  const hasSlides = useEngineSelector(engine, (e) => e.slides.length > 0, false)
  const markDirty = useWorkspace((s) => s.markDirty)
  const [menu, setMenu] = useState<{ x: number; y: number; items: MenuEntry[] } | null>(null)
  const [mathModal, setMathModal] = useState<{ mode: 'insert' | 'edit'; frameId?: number; inText?: string; initialSpec: LatexMathSpec } | null>(null)
  const [presenting, setPresenting] = useState<{ from: number; presenter: boolean; audience: Audience | null } | null>(null)
  const [findOpen, setFindOpen] = useState<false | 'find' | 'replace'>(false)
  const [matches, setMatches] = useState<Match[]>([])
  const [matchIndex, setMatchIndex] = useState(0)
  const [scale, setScale] = useState(1)
  const scaleRef = useRef(scale)
  scaleRef.current = scale
  const stageRef = useRef<HTMLDivElement>(null)
  const viewportRef = useRef<HTMLDivElement | null>(null)
  const wrapperRef = useRef<HTMLDivElement | null>(null)
  const pixelScale = useRef(1)
  /** Frames copied here, for the menu's Paste. */
  const copied = useRef<string | null>(null)

  // ── Unsaved changes follow the engine's history.
  useEffect(() => {
    // Notes and transitions can change without invalidating a slide's drawing revision, so this
    // follows the whole slide list's version.
    let revision = engine.editRevision
    let dirty = engine.state.dirty
    return engine.subscribe(() => {
      const next = engine.editRevision
      if (next !== revision || engine.state.dirty !== dirty) {
        revision = next
        dirty = engine.state.dirty
        markDirty(tab.id, dirty)
      }
    })
  }, [engine, markDirty, tab.id])

  const activeRef = useRef(active)
  activeRef.current = active
  // Another tab in front ends the show: its keys are for that tab now.
  useEffect(() => {
    if (!active) setPresenting(null)
  }, [active])

  // ── Slides picked in the sidebar, by id so they survive moves. The active slide is always picked.
  const [picked, setPicked] = useState<string[]>([])
  const pickedRef = useRef(picked)
  pickedRef.current = picked
  const pickAnchor = useRef(0)
  const currentSelectedSlides = () => computeSelectedSlides(pickedRef.current, engine.slides, engine.state.active)
  const currentSelectedElement = () => {
    const ids = engine.state.frames
    return ids.length === 1 ? (engine.elements.find((e) => e.id === ids[0]) ?? null) : null
  }
  const go = (index: number) => engine.run({ cmd: 'setActive', index })
  const presentingRef = useRef(false)
  presentingRef.current = presenting !== null
  // WebView2 drops what the page is loading from the app while it asks for a window, and the deck
  // closed with an error. So on Windows the slideshow's code comes first: there, a window can still
  // open a moment after the click.
  const showLoaded = useRef(!(platform.isTauri && platform.isWindows))
  const present = (from: number, presenter = false) => {
    if (presentingRef.current) return
    if (presenter && !showLoaded.current) {
      const start = () => {
        // A second press while it loaded.
        if (showLoaded.current) return
        showLoaded.current = true
        if (!engine.disposed && activeRef.current) present(from, presenter)
      }
      void loadPresentMode().then(start, start)
      return
    }
    if (from >= DESIGNS) from = Math.min(lastSlide.current, engine.slides.length - 1)
    endTextEditing(engine)
    // Here, in the click or key press that asked: web views refuse a window opened later.
    setPresenting({ from, presenter, audience: presenter ? openAudience(engine) : null })
  }
  const pickSlide = (index: number, mode: PickMode) => {
    const slides = engine.slides
    const activeIndex = engine.state.active
    const selectedSlides = currentSelectedSlides()
    const id = slides[index]?.id
    if (!id) return
    if (mode === 'range') {
      const [a, b] = [Math.min(pickAnchor.current, index), Math.max(pickAnchor.current, index)]
      setPicked(slides.slice(a, b + 1).map((s) => s.id))
    } else if (mode === 'toggle' && selectedSlides.includes(index)) {
      if (selectedSlides.length === 1) return
      const rest = selectedSlides.filter((i) => i !== index)
      setPicked(rest.map((i) => slides[i].id))
      pickAnchor.current = rest[0]
      // Put down the active slide, and the nearest picked one takes over.
      if (index === activeIndex) go(rest.reduce((best, i) => (Math.abs(i - index) < Math.abs(best - index) ? i : best)))
      return
    } else {
      setPicked(mode === 'toggle' ? [...selectedSlides.map((i) => slides[i].id), id] : [id])
      pickAnchor.current = index
    }
    go(index)
  }
  const pickSection = (start: number, count: number) => {
    setPicked(engine.slides.slice(start, start + count).map((s) => s.id))
    pickAnchor.current = start
    go(start)
  }
  /** The section whose name is being typed in the strip. */
  const [renaming, setRenaming] = useState<string | null>(null)
  const addSection = (index: number) => setRenaming(engine.run<string | null>({ cmd: 'addSection', index }))
  const deleteSlides = (indexes: readonly number[]) => {
    if (!indexes.length) return
    setPicked([])
    engine.run({ cmd: 'deleteSlides', indexes: [...indexes] })
  }

  const [excelModalOpen, setExcelModalOpen] = useState(false)
  const excelTarget = useMemo<LinkedDocumentTarget>(
    () => ({
      insertLinkedTable: (tag, rows, name) => {
        engine.insertLinkedTable(tag, rows, name)
      },
      updateLinkedTable: (tag, rows) => engine.updateLinkedTable(tag, rows),
      insertLinkedImage: (tag, bytes, contentType, width, height, name) => {
        engine.insertLinkedImage(tag, bytes, contentType, width, height, name)
      },
      updateLinkedImage: (tag, bytes, contentType) => engine.updateLinkedImage(tag, bytes, contentType),
      clearLinkTag: (tag) => engine.clearLinkTag(tag),
      linkedTags: () => engine.linkedTags().map((t) => t.tag),
      subscribe: engine.subscribe,
    }),
    [engine],
  )
  const linksChangedRef = useRef(false)
  const finishNotes = useRef(() => {})
  const excelLinks = useExcelLinks(
    excelTarget,
    tab.bytes,
    () => {
      linksChangedRef.current = true
      markDirty(tab.id, true)
    },
    tab.loadId,
    tab.id,
  )
  useEffect(() => {
    useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
  }, [tab.id, tab.loadId])
  const onPixelScale = useCallback((s: number) => {
    pixelScale.current = s
  }, [])
  const excelLinksRef = useRef(excelLinks)
  excelLinksRef.current = excelLinks
  useEffect(() => {
    if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) Object.assign(window, { __slidesLinks: excelLinks })
  }, [excelLinks])
  const openExcelSource = (link: ExcelLink) => {
    const open = findOpenWorkbook(link)
    if (open) useWorkspace.getState().activate(open.tabId)
    else if (link.workbookPath) void useWorkspace.getState().openPaths([link.workbookPath])
  }

  // ── A video link playing over its poster while editing. It plays while its frame, with that link, is the one picked.
  const [playing, setPlaying] = useState<{ slide: string; id: string; url: string; embed?: string } | null>(null)
  const playVideo = (id: string) => {
    const el = engine.elements.find((x) => x.id === id)
    const media = el?.clip?.media
    const at = engine.slideAt(engine.state.active)?.id
    if (media && at && engine.state.frames.join() === id) {
      setPlaying({ slide: at, id, url: media })
      return true
    }
    const url = el?.link?.url
    const video = url ? parseVideoLink(url) : null
    const slide = engine.slideAt(engine.state.active)?.id
    if (!url || !video || !slide || engine.state.frames.join() !== id) return false
    setPlaying({ slide, id, url, embed: video.embedUrl })
    return true
  }
  useEffect(() => {
    if (!playing) return
    const check = () => {
      if (presenting !== null) {
        setPlaying(null)
        return
      }
      const slideId = engine.slideAt(engine.state.active)?.id
      const ids = engine.state.frames
      const sel = ids.length === 1 ? (engine.elements.find((e) => e.id === ids[0]) ?? null) : null
      if (slideId !== playing.slide || sel?.id !== playing.id || (sel.clip?.media ?? sel.link?.url) !== playing.url) {
        setPlaying(null)
      }
    }
    check()
    return engine.subscribe(check)
  }, [engine, playing, presenting])
  const shownVideo = playing && presenting === null ? playing : null

  // ── Cropping the selected picture, on the slide.
  const [crop, setCrop] = useState<{ el: Element; src: string; frame: Rect; image: Rect } | null>(null)
  const startCrop = () => {
    const el = currentSelectedElement()
    const slide = wrapperRef.current?.getBoundingClientRect()
    if (!el || !slide || !el.media || !croppable(el, engine.state.frames.length)) return
    const src = engine.media.url(el.media)
    if (!src) return
    const k = pixelScale.current
    const frame = { x: slide.left + el.x * k, y: slide.top + el.y * k, width: el.width * k, height: el.height * k }
    const [l, t, r, b] = el.crop ?? [0, 0, 0, 0]
    const iw = frame.width / Math.max(0.01, 1 - l - r)
    const ih = frame.height / Math.max(0.01, 1 - t - b)
    setCrop({ el, src, frame, image: { x: frame.x - l * iw, y: frame.y - t * ih, width: iw, height: ih } })
  }
  const endCrop = (frame?: Rect, image?: Rect) => {
    setCrop(null)
    if (!crop || !frame || !image) return
    const { el, frame: start } = crop
    // From screen pixels to the slide's.
    const k = start.width / el.width
    const shares = [(frame.x - image.x) / image.width, (frame.y - image.y) / image.height, (image.x + image.width - frame.x - frame.width) / image.width, (image.y + image.height - frame.y - frame.height) / image.height]
    const before = el.crop ?? [0, 0, 0, 0]
    if (shares.every((v, i) => Math.abs(v - before[i]) < 1e-4)) return
    engine.run({
      cmd: 'crop',
      id: Number(el.id),
      left: shares[0],
      top: shares[1],
      right: shares[2],
      bottom: shares[3],
      x: el.x + (frame.x - start.x) / k,
      y: el.y + (frame.y - start.y) / k,
      w: frame.width / k,
      h: frame.height / k,
    })
  }

  // Trackpad pinch / ⌘-scroll zoom with a live preview, committed when the gesture ends.
  usePinchZoom(stageRef, {
    getZoom: () => scaleRef.current,
    setZoom: (z) => setScale(z),
    commit: (z, anchor) => zoomAround(() => setScale(z), anchor),
    target: () => wrapperRef.current,
    min: 0.25,
    max: 4,
  })

  /**
   * Zoom while keeping one point of the slide where it is on screen: the pointer for a pinch,
   * the middle of the view for buttons and keys.
   */
  const zoomAround = (apply: () => void, at?: { x: number; y: number }) => {
    const viewport = viewportRef.current
    const wrapper = wrapperRef.current
    if (!viewport || !wrapper) return apply()
    const view = viewport.getBoundingClientRect()
    const before = wrapper.getBoundingClientRect()
    const point = at ?? { x: view.left + view.width / 2, y: view.top + view.height / 2 }
    const fx = (point.x - before.left) / before.width
    const fy = (point.y - before.top) / before.height
    apply()
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        const after = wrapper.getBoundingClientRect()
        viewport.scrollLeft += after.left + fx * after.width - point.x
        viewport.scrollTop += after.top + fy * after.height - point.y
      }),
    )
  }
  const zoomStep = (dir: 'in' | 'out' | 'fit' | 'reset') => {
    if (dir === 'fit' || dir === 'reset') return setScale(1)
    const next = stepZoom(ZOOM_STEPS, scaleRef.current, dir)
    if (next) zoomAround(() => setScale(next))
  }

  // ── Inserting things
  const addImages = async (files: readonly File[]) => {
    for (const file of files) {
      const { bytes, type, width, height } = await loadImage(file, engine)
      engine.doc.insertImage(bytes, type, width, height, file.name)
      engine.refresh()
    }
  }
  const insertImage = async () => addImages(await platform.pickImages({ multiple: true }))
  /** Pictures dropped on the slide go in where they're dropped, or as near as keeps them on it. */
  const dropImages = async (read: () => Promise<File[]>, clientX: number, clientY: number) => {
    const box = wrapperRef.current?.getBoundingClientRect()
    const slide = engine.slideAt(engine.state.active)?.id
    if (!box || !slide) return
    const [x, y] = [(clientX - box.left) / pixelScale.current, (clientY - box.top) / pixelScale.current]
    const pictures: (Awaited<ReturnType<typeof loadImage>> & { name: string })[] = []
    try {
      for (const file of await read()) pictures.push({ ...(await loadImage(file, engine)), name: file.name })
    } catch (err) {
      return void platform.showError(err instanceof Error ? err.message : String(err), 'Couldn’t add the picture')
    }
    if (engine.disposed) return
    // They go on the slide they were dropped on, though someone goes elsewhere while they're read.
    const index = engine.slides.findIndex((s) => s.id === slide)
    const at = index >= 0 ? index : engine.designs.find((d) => d.id === slide)?.index
    if (at === undefined) return
    if (at !== engine.state.active) go(at)
    engine.run({ cmd: 'beginGroup' })
    try {
      pictures.forEach(({ bytes, type, width, height, name }, i) => {
        const id = engine.doc.insertImage(bytes, type, width, height, name)
        engine.refresh()
        const el = engine.elements.find((e) => e.id === id)
        if (!el) return
        const within = (middle: number, size: number, all: number) => Math.max(0, Math.min(middle - size / 2 + i * 16, all - size))
        engine.run({ cmd: 'setBox', id: Number(id), x: within(x, el.width, engine.width), y: within(y, el.height, engine.height), w: el.width, h: el.height, rot: 0 })
      })
    } finally {
      engine.run({ cmd: 'endGroup' })
    }
  }

  /** Puts copied slides after the one at `after`, and picks them. */
  const pasteSlides = async (slides: Uint8Array | 'gone', after: number) => {
    const count = await engine.pasteSlides(slides, after)
    if (!count) return
    pickAnchor.current = after + 1
    setPicked(engine.slides.slice(after + 1, after + 1 + count).map((s) => s.id))
  }
  const pasteSlidesRef = useRef(pasteSlides)
  pasteSlidesRef.current = pasteSlides

  // Pasting an image anywhere in the deck (not in a text field) puts it on the slide, and slides go after the ones picked.
  const addImagesRef = useRef(addImages)
  addImagesRef.current = addImages
  useEffect(() => {
    if (!active) return
    const onPaste = (e: ClipboardEvent) => {
      if (isTextTarget(e.target) || document.querySelector('.present, .presenter')) return
      const slides = engine.state.editing ? null : slidesIn(e.clipboardData)
      if (slides) {
        e.preventDefault()
        e.stopImmediatePropagation()
        if (!engine.onDesigns) void pasteSlidesRef.current(slides, Math.max(...currentSelectedSlides()))
        return
      }
      if (pastesPlain() && e.clipboardData?.getData('text/plain')) return
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith('image/'))
      const missing = missingPicture(e.clipboardData, SLIDES_CLIPBOARD)
      if (!files.length && !missing) return
      e.preventDefault()
      e.stopImmediatePropagation()
      if (!missing) return void addImagesRef.current(files)
      // The deck may have closed while the other app sent the picture.
      void missing.then((file) => (file && !engine.disposed ? addImagesRef.current([file]) : undefined)).catch(pasteFailed)
    }
    window.addEventListener('paste', onPaste, true)
    return () => window.removeEventListener('paste', onPaste, true)
  }, [active])

  // ── Arranging objects
  const arrange = (how: Restack) => {
    if (engine.state.frames.length) engine.run({ cmd: 'restack', how })
  }

  const insertTable = (rows: number, cols: number) => engine.run({ cmd: 'insertTable', rows, cols })

  const insertVideo = async (raw: string) => {
    const link = parseVideoLink(raw)
    if (!link) {
      await platform.showError('Paste the link of a YouTube or Vimeo video. For a video from anywhere else, download it and add it with “Video or sound file”.', 'Writan can’t play that link on a slide')
      return false
    }
    const poster = await videoPoster(link)
    const blob = await (await fetch(poster)).blob()
    const bytes = new Uint8Array(await blob.arrayBuffer())
    const id = engine.doc.insertImage(bytes, blob.type || 'image/png', 1280, 720, `Video: ${link.url}`)
    engine.refresh()
    engine.run({ cmd: 'link', id: Number(id), url: link.url })
    return true
  }

  const insertClip = async () => {
    const { CLIP_TYPES, MOST, readClip } = await import('./clips')
    const file = await platform.pickFile('Videos and sounds', CLIP_TYPES)
    if (!file) return false
    if (file.size > MOST) {
      await platform.showError(`A video or sound in a presentation can be at most ${MOST / 1e6} MB. This one is ${Math.round(file.size / 1e6)} MB. A smaller copy, or a link to it online, works.`, 'That file is too big')
      return false
    }
    // As text, it's a third bigger, and a change to a shared document has a limit.
    if (useCollab.getState()[tab.id] && (file.size * 4) / 3 > MAX_CHANGE * 0.95) {
      await platform.showError(`While a document is shared, a video or sound added to it can be at most ${Math.floor((MAX_CHANGE * 0.95 * 0.75) / 1e6)} MB. Add this one before you share.`, 'That’s too big to share')
      return false
    }
    const [read] = await Promise.all([readClip(file).catch(() => null), engine.loadCommands().catch(() => {})])
    if (engine.disposed) return false
    if (!read) {
      await platform.showError(`Pick an ${CLIP_TYPES.slice(0, -1).join(', ')} or ${CLIP_TYPES.at(-1)} file.`, 'Writan can’t add that file')
      return false
    }
    const { video, type, poster, width, height, length } = read
    const media = engine.doc.addPicture(new Uint8Array(await file.arrayBuffer()), type)
    engine.run({ cmd: 'insertClip', clip: { video, media, poster: engine.doc.addPicture(poster.bytes, poster.type), width, height, length, name: file.name } })
    return true
  }

  /** For a slide after the one `after` finds, or the current one. */
  const newSlideMenu = (anchor: { x: number; y: number }, after = () => [engine.state.active]) => {
    const add = (cmd: { cmd: string; template?: string; layout?: string }) => after().forEach((at) => engine.run({ ...cmd, after: at }))
    const themed = engine.layouts.length > 1 && engine.layouts.some((layout) => layout.path.startsWith('ppt/writan-design/') && !layout.path.startsWith('ppt/writan-design/default/'))
    const items: MenuEntry[] = themed
      ? []
      : NEW_SLIDE_TEMPLATES.map((template) => ({
          label: templateLabel(template),
          onSelect: () => {
            if (engine.commandsHere) add({ cmd: 'addTemplate', template })
            else void engine.loadCommands().then(() => !engine.disposed && add({ cmd: 'addTemplate', template }))
          },
        }))
    if (engine.layouts.length > 1) {
      const layouts = engine.layouts.filter((l) => !l.path.startsWith('ppt/writan-design/default/'))
      layouts.forEach((l, i) => items.push({ label: l.name, separatorBefore: !themed && i === 0, onSelect: () => add({ cmd: 'addSlide', layout: l.path }) }))
    }
    setMenu({ ...anchor, items })
  }

  const slideMenu = (index: number, x: number, y: number) => {
    const slides = engine.slides
    const selectedSlides = currentSelectedSlides()
    const kept = keptSlides()
    const chosen = follow(engine, slides, selectedSlides)
    /** Does something with the one slide the menu is for, if it's still there. */
    const on = (f: (at: number) => unknown) => () => chosen().slice(0, 1).forEach(f)
    const duplicate = () => engine.run({ cmd: 'duplicateSlides', indexes: chosen() })
    const allHidden = selectedSlides.every((i) => slides[i].hidden)
    // Not those someone else has hidden or shown since.
    const toggle = { label: allHidden ? 'Show in slideshow' : 'Hide in slideshow', icon: <EyeOff size={14} />, onSelect: () => engine.run({ cmd: 'toggleHidden', indexes: chosen().filter((i) => allHidden === !!engine.slides[i].hidden) }) }
    const clipboard: MenuEntry[] = [
      { label: 'Cut', icon: <Scissors size={14} />, shortcut: 'Mod+X', onSelect: () => copySlidesFromMenu(engine, chosen()) && (keepCut(), deleteSlides(chosen())) },
      { label: 'Copy', icon: <Copy size={14} />, shortcut: 'Mod+C', onSelect: () => copySlidesFromMenu(engine, chosen()) },
      ...(kept ? [{ label: 'Paste', icon: <ClipboardPaste size={14} />, shortcut: 'Mod+V', onSelect: () => chosen().slice(-1).forEach((at) => void pasteSlides(kept, at)) }] : []),
    ]
    if (selectedSlides.length > 1) {
      setMenu({
        x,
        y,
        items: [
          ...clipboard,
          { label: `Duplicate ${selectedSlides.length} slides`, separatorBefore: true, icon: <Copy size={14} />, onSelect: duplicate },
          toggle,
          { label: `Delete ${selectedSlides.length} slides`, icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => deleteSlides(chosen()) },
        ],
      })
      return
    }
    setMenu({
      x,
      y,
      items: [
        ...clipboard,
        {
          label: 'New slide after',
          separatorBefore: true,
          icon: <Plus size={14} />,
          onSelect: on((at) => {
            // New slides go after the current one.
            go(at)
            newSlideMenu({ x, y }, chosen)
          }),
        },
        { label: 'Duplicate slide', icon: <Copy size={14} />, onSelect: duplicate },
        toggle,
        ...(index > 0 ? [{ label: 'Move up', icon: <ArrowUp size={14} />, onSelect: on((at) => at > 0 && engine.run({ cmd: 'moveSlide', from: at, to: at - 1 })) }] : []),
        ...(index < slides.length - 1 ? [{ label: 'Move down', icon: <ArrowDown size={14} />, onSelect: on((at) => engine.run({ cmd: 'moveSlide', from: at, to: at + 1 })) }] : []),
        { label: 'Add section', icon: <FolderPlus size={14} />, separatorBefore: true, onSelect: on(addSection) },
        { label: 'History', icon: <History size={14} />, onSelect: on((at) => showPartHistory(tab.id, { kind: 'slide', id: engine.slides[at].id, number: at + 1 })) },
        { label: 'Delete slide', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => deleteSlides(chosen()) },
      ],
    })
  }

  // ── Layouts and masters, edited in place of the slides. Leaving goes back to the slide shown before.
  const lastSlide = useRef(0)
  const editLayouts = () => {
    lastSlide.current = engine.state.active
    if (engine.commandsHere) engine.run({ cmd: 'editDesigns' })
    else void engine.loadCommands().then(() => !engine.disposed && engine.run({ cmd: 'editDesigns' }))
  }
  const leaveLayouts = () => go(Math.min(lastSlide.current, engine.slides.length - 1))
  const designMenu = (index: number, x: number, y: number) => {
    const design = engine.designs[index - DESIGNS]
    if (!design) return
    // Someone else can move it while the menu is open, or delete it.
    const on = (f: (index: number) => unknown) => () => engine.designs.filter((d) => d.id === design.id).forEach((d) => f(d.index))
    const move = (cmd: string, index: number, to: number) => to >= 0 && to < (design.master ? masterCount(engine) : placeOfLayout(engine, index).count) && engine.run({ cmd, index, to })
    const items: MenuEntry[] = [{ label: 'New layout', icon: <Plus size={14} />, onSelect: on((index) => engine.run({ cmd: 'addLayout', index, copy: false })) }]
    if (design.master) {
      items.push(
        { label: 'New master', icon: <Plus size={14} />, onSelect: () => addMaster(engine) },
        { label: 'Duplicate master', icon: <Copy size={14} />, onSelect: on((index) => engine.run({ cmd: 'copyMaster', index })) },
        ...(placeOfMaster(engine, index) > 0 ? [{ label: 'Move up', icon: <ArrowUp size={14} />, onSelect: on((index) => move('moveMaster', index, placeOfMaster(engine, index) - 1)) }] : []),
        ...(placeOfMaster(engine, index) < masterCount(engine) - 1 ? [{ label: 'Move down', icon: <ArrowDown size={14} />, onSelect: on((index) => move('moveMaster', index, placeOfMaster(engine, index) + 1)) }] : []),
        { label: 'Delete master', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, disabled: design.slides > 0 || masterCount(engine) < 2, onSelect: on((index) => engine.run({ cmd: 'deleteMaster', index })) },
      )
    } else {
      const { at, count } = placeOfLayout(engine, index)
      items.push(
        { label: 'Duplicate layout', icon: <Copy size={14} />, onSelect: on((index) => engine.run({ cmd: 'addLayout', index, copy: true })) },
        ...(at > 0 ? [{ label: 'Move up', icon: <ArrowUp size={14} />, onSelect: on((index) => move('moveLayout', index, placeOfLayout(engine, index).at - 1)) }] : []),
        ...(at < count - 1 ? [{ label: 'Move down', icon: <ArrowDown size={14} />, onSelect: on((index) => move('moveLayout', index, placeOfLayout(engine, index).at + 1)) }] : []),
        { label: 'Delete layout', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, disabled: design.slides > 0 || count < 2, onSelect: on((index) => engine.run({ cmd: 'deleteLayout', index })) },
      )
    }
    setMenu({ x, y, items })
  }
  const designCb = useRef({ go, designMenu })
  designCb.current = { go, designMenu }

  const sectionMenu = (at: number, x: number, y: number) => {
    const { id, count } = engine.sections[at]
    const last = engine.sections.length - 1
    const start = engine.sections.slice(0, at).reduce((n, s) => n + s.count, 0)
    const own = follow(engine, engine.slides, engine.slides.slice(start, start + count).map((_, i) => start + i))
    // Someone else can move it while the menu is open, or put slides in it.
    const move = (by: number) => {
      const now = engine.sections.findIndex((s) => s.id === id)
      if (now >= 0 && now + by >= 0) engine.run({ cmd: 'moveSection', id, to: now + by })
    }
    setMenu({
      x,
      y,
      items: [
        { label: 'Rename section', icon: <Pencil size={14} />, onSelect: () => setRenaming(id) },
        ...(at > 0 ? [{ label: 'Move up', icon: <ArrowUp size={14} />, onSelect: () => move(-1) }] : []),
        ...(at < last ? [{ label: 'Move down', icon: <ArrowDown size={14} />, onSelect: () => move(1) }] : []),
        { label: 'Remove section', icon: <FolderMinus size={14} />, separatorBefore: true, onSelect: () => engine.run({ cmd: 'removeSection', id, slides: false }) },
        ...(last > 0 ? [{ label: 'Remove all sections', icon: <FolderMinus size={14} />, onSelect: () => engine.run({ cmd: 'removeAllSections' }) }] : []),
        ...(count
          ? [
              {
                label: count === 1 ? 'Delete section and slide' : `Delete section and ${count} slides`,
                icon: <Trash2 size={14} />,
                danger: true,
                separatorBefore: true,
                onSelect: () => {
                  let from = 0
                  const now = engine.sections.find((s) => s.id === id || void (from += s.count))
                  const slides = own()
                  const moved = slides.filter((i) => !now || i < from || i >= from + now.count)
                  // It stays with the ones put in it since.
                  if (!now || slides.length - moved.length < now.count) return deleteSlides(slides)
                  setPicked([])
                  engine.run({ cmd: 'beginGroup' })
                  deleteSlides(moved)
                  // With its slides, in one change: someone could put one in it between two.
                  engine.run({ cmd: 'removeSection', id, slides: true })
                  engine.run({ cmd: 'endGroup' })
                },
              },
            ]
          : []),
      ],
    })
  }

  const openMathModal = (frameId?: number) => {
    if (frameId != null) {
      const target = engine.elements.find((e) => Number(e.id) === frameId)
      const parsed = parseLatexTag(target?.mathTag)
      if (parsed) {
        setMathModal({ mode: 'edit', frameId, initialSpec: parsed })
        return true
      }
    }
    // One in text, as PowerPoint makes them.
    const inText = engine.doc.selectedEquation()
    const parsed = parseLatexTag(inText)
    if (parsed) {
      setMathModal({ mode: 'edit', inText, initialSpec: parsed })
      return true
    }
    if (frameId != null) return false
    const sel = engine.state.frames.length === 1 ? engine.elements.find((e) => e.id === engine.state.frames[0]) : null
    const existing = parseLatexTag(sel?.mathTag)
    if (sel && existing) {
      setMathModal({ mode: 'edit', frameId: Number(sel.id), initialSpec: existing })
      return true
    }
    setMathModal({ mode: 'insert', initialSpec: { latex: '', display: true, fontSizePt: 28, color: '#000000' } })
    return true
  }
  const openMathModalRef = useRef(openMathModal)
  openMathModalRef.current = openMathModal

  // A picture, in the Images editor; saving there puts it back on every slide that shows it, as one change.
  const editImage = (id: string) => {
    const el = engine.elements.find((x) => x.id === id)
    const bytes = el?.type === 'image' && el.media && !el.linkTag && !el.mathTag ? engine.doc.media(el.media) : undefined
    if (!el?.media || !bytes) return
    void editPicture(tab.id, { key: el.media, bytes, name: el.media }, (key, edited, type, reshape) => engine.replaceMedia(key, edited, type, reshape))
  }

  const openFrame = (id: string) => {
    if (openMathModal(Number(id))) return true
    return playVideo(id)
  }

  // ── Comments. They're written and shown in the inspector.
  const [draftComment, setDraftComment] = useState<DraftComment | null>(null)
  const [pickedComment, setPickedComment] = useState<string | null>(null)
  const showInspector = () => {
    const { rightOpen, toggleRight } = useWorkspace.getState()
    if (!rightOpen.pptx) toggleRight('pptx', tab.id)
  }
  const commentFailed = (error: string | null) => {
    if (error) void showDialog({ kind: 'info', title: 'Can’t change the comment', message: error, buttons: [{ label: 'OK', value: 'ok', primary: true }], cancelValue: 'ok' })
  }
  const comments: CommentActions = {
    add: () => {
      const openDraft = () => {
        const slide = engine.slides[engine.state.active]
        if (!slide || engine.disposed) return
        showInspector()
        setPickedComment(null)
        setDraftComment({ slide: slide.id, target: engine.commentTarget() })
      }
      if (engine.commandsHere) openDraft()
      else void engine.loadCommands().then(openDraft)
    },
    pick: (id) => {
      setPickedComment(id)
      const on = engine.slides[engine.state.active]?.comments?.find((c) => c.id === id)?.frame
      // Only a shape of its own can be selected, not one in a group.
      if (on && !engine.state.editing && engine.elements.some((el) => el.id === on)) engine.run({ cmd: 'selectFrames', ids: [Number(on)] })
    },
    run: (op) => {
      if (engine.commandsHere) commentFailed(engine.comment(engine.state.active, op))
      else void engine.loadCommands().then(() => !engine.disposed && commentFailed(engine.comment(engine.state.active, op)))
    },
    post: (text, author) => {
      const target = draftComment
      setDraftComment(null)
      const send = () => {
        const at = target ? engine.slides.findIndex((s) => s.id === target.slide) : -1
        if (at < 0 || !target || engine.disposed) return keepTyped(tab.id, text)
        const before = new Set(engine.slides[at].comments?.map((c) => c.id))
        commentFailed(engine.comment(at, { do: 'add', target: target.target, author, text }))
        setPickedComment(engine.slides[at]?.comments?.find((c) => !before.has(c.id))?.id ?? null)
      }
      if (engine.commandsHere) send()
      else void engine.loadCommands().then(send)
    },
    cancel: () => setDraftComment(null),
  }
  const commentsRef = useRef(comments)
  commentsRef.current = comments
  const commentActions = useMemo<CommentActions>(
    () => ({
      add: () => commentsRef.current.add(),
      pick: (id) => commentsRef.current.pick(id),
      run: (op) => commentsRef.current.run(op),
      post: (text, author) => commentsRef.current.post(text, author),
      cancel: () => commentsRef.current.cancel(),
    }),
    [],
  )
  const commentMarks = useMemo(
    () => ({
      picked: pickedComment,
      onPick: (id: string) => {
        showInspector()
        commentsRef.current.pick(id)
      },
      onMove: (id: string, x: number, y: number) => commentsRef.current.run({ do: 'place', on: id, x, y }),
    }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [pickedComment],
  )

  // ── Animations: the inspector lists them, and they play and have their paths on the slide.
  const [animatingNow, setAnimating] = useState<Animating>(NOT_ANIMATING)
  const animating = useMemo(() => ({ state: animatingNow, onState: (change: Partial<Animating>) => setAnimating((was) => ({ ...was, ...change })) }), [animatingNow])
  const overSlide = useCallback(
    (at: { left: number; top: number; px: number }) => (
      <Suspense fallback={null}>
        <AnimationsOverlay engine={engine} at={at} {...animating} />
      </Suspense>
    ),
    [engine, animating],
  )
  const { animated, at: activeSlide } = useEngineSelector(engine, (e) => ({ animated: !!e.slides[e.state.active]?.animated, at: e.state.active }), { animated: false, at: 0 })
  // What was being done was on the slide before.
  useEffect(() => setAnimating(NOT_ANIMATING), [activeSlide])

  // ── Right-click on the slide: the canvas picks what was clicked; the menu is ours.
  const objectMenu = (x: number, y: number) => {
    const ids = engine.state.frames
    const items: MenuEntry[] = []
    const copy = () => {
      const frames = engine.doc.copyFrames()
      if (frames === '[]') return false
      copied.current = frames
      return true
    }
    if (ids.length) {
      items.push(
        {
          label: 'Cut',
          icon: <Scissors size={14} />,
          shortcut: 'Mod+X',
          onSelect: () => {
            if (copy()) engine.run({ cmd: 'delete' })
          },
        },
        { label: 'Copy', icon: <Copy size={14} />, shortcut: 'Mod+C', onSelect: copy },
      )
    }
    if (copied.current) items.push({ label: 'Paste', icon: <ClipboardPaste size={14} />, shortcut: 'Mod+V', onSelect: () => void engine.pasteFrames(copied.current!) })
    const comment: MenuEntry[] = engine.onDesigns
      ? []
      : [{ label: 'Add comment', icon: <MessageSquarePlus size={14} />, shortcut: keysFor('pptx.comment'), separatorBefore: items.length > 0 || ids.length > 0, onSelect: () => comments.add() }]
    if (!ids.length) {
      items.push(...comment)
      if (items.length) setMenu({ x, y, items })
      return
    }
    const el = ids.length === 1 ? engine.elements.find((e) => e.id === ids[0]) ?? null : null
    if (el?.mathTag || engine.doc.selectedEquation()) {
      items.push({ label: 'Edit equation', icon: <Sigma size={14} />, onSelect: () => openMathModal() })
    }
    items.push({ label: 'Duplicate', icon: <Copy size={14} />, shortcut: keysFor('pptx.duplicate'), onSelect: () => engine.run({ cmd: 'duplicate' }) })
    const media = el?.type === 'image' && el.media && !el.mathTag && !el.clip ? engine.doc.media(el.media) : undefined
    if (el?.media && media) items.push(...pictureItems({ bytes: () => media, name: el.media, crop: el.crop }, el.linkTag ? null : () => void editImage(el.id)))
    if (croppable(el, ids.length)) items.push({ label: 'Crop', icon: <Crop size={14} />, onSelect: startCrop })
    if (ids.length > 1) items.push({ label: 'Group', disabled: !canGroup(engine), icon: <Group size={14} />, shortcut: keysFor('pptx.group'), separatorBefore: true, onSelect: () => engine.run({ cmd: 'group' }) })
    else if (el?.type === 'group') items.push({ label: 'Ungroup', icon: <Ungroup size={14} />, shortcut: keysFor('pptx.ungroup'), separatorBefore: true, onSelect: () => engine.run({ cmd: 'ungroup' }) })
    const can = engine.state.restack
    const layer = (label: string, how: Restack, icon: React.ReactNode, first = false): MenuEntry => ({
      label,
      icon,
      shortcut: keysFor(`pptx.${how}`),
      separatorBefore: first,
      disabled: !can.includes(how),
      onSelect: () => arrange(how),
    })
    items.push(
      layer('Bring to Front', 'front', <BringToFront size={14} />, true),
      layer('Bring Forward', 'forward', <MoveUp size={14} />),
      layer('Send Backward', 'backward', <MoveDown size={14} />),
      layer('Send to Back', 'back', <SendToBack size={14} />),
      ...comment,
      { label: 'Delete', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => engine.run({ cmd: 'delete' }) },
    )
    setMenu({ x, y, items })
  }

  // Shortcut actions (see state/shortcuts.ts); they read live state from the engine.
  const arrangeKey = (how: Restack) => {
    if (engine.state.editing || !engine.state.frames.length) return false
    arrange(how)
  }
  const textKey = (key: 'b' | 'i' | 'u') => {
    if (!engine.state.editing && !engine.state.frames.length) return false
    toggleText(engine, key)
  }

  // ── Speaker notes. In a short window they give way to the slide, until they're asked for there
  // (state/tileFit.ts). Hiding them there leaves them on for a taller window.
  const [notesOn, setNotesOn] = useState(true)
  const short = useTileFit((s) => s.height < SHORT_WINDOW)
  const [notesWhenShort, setNotesWhenShort] = useState(false)
  const notesOpen = notesOn && (!short || notesWhenShort)
  const toggleNotes = () => {
    if (!short) return setNotesOn((on) => !on)
    setNotesWhenShort(!notesOpen)
    if (!notesOpen) setNotesOn(true)
  }
  const toggleNotesRef = useRef(toggleNotes)
  toggleNotesRef.current = toggleNotes

  // ── Find across every slide's text and notes.
  const findQuery = useRef('')
  const runFind = (query: string, from?: { index: number; skip?: Match }) => {
    findQuery.current = query.trim()
    const found = findQuery.current ? engine.run<Match[]>({ cmd: 'find', query: findQuery.current }).map((m) => ({ ...m, on: engine.slides[m.slide]?.id })) : []
    // After a replace, carry on from the same place, past what was just changed.
    let index = 0
    if (from) {
      index = Math.min(from.index, found.length)
      if (from.skip && found[index]?.slide === from.skip.slide && found[index].id === from.skip.id) index++
      if (index >= found.length) index = 0
    }
    setMatches(found)
    setMatchIndex(index)
    if (found[index]) goToMatch(found[index])
  }
  const replaceCurrent = (by: string) => {
    const m = matches[matchIndex]
    if (!m || !findQuery.current) return
    // Before it changes: a new slide's id does too.
    const skip = { slide: slideOf(m), id: m.id }
    const changed = engine.run<number>({ cmd: 'replaceMatch', index: matchIndex, text: by })
    runFind(findQuery.current, { index: matchIndex, skip: changed ? skip : undefined })
  }
  const replaceAll = (by: string) => {
    if (!matches.length || !findQuery.current) return
    engine.run({ cmd: 'replaceAll', text: by })
    runFind(findQuery.current, { index: 0 })
  }
  /** Where a match's slide is now. */
  const slideOf = (m: Match) => {
    const at = engine.slides.findIndex((s) => s.id === m.on)
    return at < 0 ? m.slide : at
  }
  const goToMatch = (m: Match) => {
    go(slideOf(m))
    engine.run({ cmd: 'selectFrames', ids: m.id ? [Number(m.id)] : [] })
    if (!m.id && !notesOpen) toggleNotes()
  }
  const foundInNotes = useMemo(() => {
    const m = findOpen ? matches[matchIndex] : undefined
    return m && !m.id ? { slide: m.on, query: findQuery.current } : null
  }, [findOpen, matches, matchIndex])
  const stepFind = (delta: number) => {
    if (!matches.length) return
    const next = (matchIndex + delta + matches.length) % matches.length
    setMatchIndex(next)
    goToMatch(matches[next])
  }

  const finishTyping = () => {
    finishNotes.current()
    finishAltText()
  }

  // ── Shell integration
  useEffect(
    () =>
      registerEditor(tab.id, {
        // Notes and alt text typed a moment ago, which aren't in the deck yet.
        prepareSave: finishTyping,
        commitPending: async () => finishTyping(),
        getRevision: () => engine.editRevision,
        // WordArt changed a moment ago is bent once its new letters are read.
        slidesPdfSnapshot: () => {
          const snapshot = () => engine.drawWhole(() => slidesPdfSnapshot(engine), { outlines: true })
          return engine.outlined()?.then(snapshot) ?? snapshot()
        },
        getBytes: async () => excelLinksRef.current.writeToBytes(engine.save()),
        preview: async () => (await import('../../lib/previews/draw')).slidesPreview(engine),
        markSaved: () => {
          engine.run({ cmd: 'markSaved' })
          linksChangedRef.current = false
          engine.doc.recoveryStart()
          markDirty(tab.id, false)
        },
        takeRecoveryDelta: () => {
          if (linksChangedRef.current) return null
          const delta = engine.doc.recoveryTake()
          return delta === undefined ? null : delta
        },
        resetRecoveryJournal: () => {
          linksChangedRef.current = false
          engine.doc.recoveryStart()
        },
        find: () => setFindOpen('find'),
        replace: () => setFindOpen('replace'),
        zoom: (dir) => zoomStep(dir),
        objectKeysOff: () => !!engine.state.editing || presentingRef.current,
        actions: {
          ...painterActions(() => engine),
          'text.bold': () => textKey('b'),
          'text.italic': () => textKey('i'),
          'text.underline': () => textKey('u'),
          'pptx.new-slide': () => (engine.onDesigns ? false : void engine.run({ cmd: 'addSlide', after: engine.state.active, layout: null })),
          // With the keyboard in the slide list, it's the slides that are picked.
          'pptx.duplicate': () => {
            if (engine.state.frames.length && !document.activeElement?.closest('.slide-list')) engine.run({ cmd: 'duplicate' })
            else if (engine.onDesigns) engine.run({ cmd: 'addLayout', index: engine.state.active, copy: true })
            else engine.run({ cmd: 'duplicateSlides', indexes: currentSelectedSlides() })
          },
          'pptx.group': () => {
            if (engine.state.frames.length > 1) engine.run({ cmd: 'group' })
          },
          'pptx.ungroup': () => {
            if (currentSelectedElement()?.type === 'group') engine.run({ cmd: 'ungroup' })
          },
          'pptx.front': () => arrangeKey('front'),
          'pptx.forward': () => arrangeKey('forward'),
          'pptx.backward': () => arrangeKey('backward'),
          'pptx.back': () => arrangeKey('back'),
          'pptx.comment': () => (engine.onDesigns ? false : commentsRef.current.add()),
          'pptx.notes': () => (engine.onDesigns ? false : toggleNotesRef.current()),
          'pptx.present': () => present(engine.state.active),
          'pptx.present-start': () => present(0),
          'pptx.presenter': () => present(engine.state.active, true),
          'pptx.math': () => openMathModalRef.current(),
        },
        print: () => printSlides(engine),
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tab.id, markDirty, engine],
  )

  // Stable callback bundles so memoized child panes only re-render when their own slice changes.
  const stripRef = useRef({ pickSlide, pickSection, slideMenu, sectionMenu, deleteSelected: () => deleteSlides(currentSelectedSlides()) })
  stripRef.current = { pickSlide, pickSection, slideMenu, sectionMenu, deleteSelected: () => deleteSlides(currentSelectedSlides()) }
  const strip = useMemo(
    () => ({
      onSelect: (index: number, mode: PickMode) => stripRef.current.pickSlide(index, mode),
      onSelectSection: (start: number, count: number) => stripRef.current.pickSection(start, count),
      onMove: (from: number, to: number, section?: string) => engine.run({ cmd: 'moveSlide', from, to, section }),
      onMoveSection: (id: string, to: number) => engine.run({ cmd: 'moveSection', id, to }),
      onRename: (id: string, name: string | null) => {
        setRenaming(null)
        if (name) engine.run({ cmd: 'renameSection', id, name })
      },
      onSectionMenu: (at: number, x: number, y: number) => stripRef.current.sectionMenu(at, x, y),
      onMenu: (index: number, x: number, y: number) => stripRef.current.slideMenu(index, x, y),
      onDelete: () => stripRef.current.deleteSelected(),
    }),
    [engine],
  )

  const canvasCbRef = useRef({ objectMenu, openFrame })
  canvasCbRef.current = { objectMenu, openFrame }
  const canvasCb = useMemo(
    () => ({
      onContextMenu: (x: number, y: number) => canvasCbRef.current.objectMenu(x, y),
      onOpenFrame: (id: string) => canvasCbRef.current.openFrame(id),
    }),
    [],
  )
  const shownClip = useEngineSelector(engine, (e) => (shownVideo && !shownVideo.embed ? e.elements.find((x) => x.id === shownVideo.id)?.clip : undefined), undefined)
  const frameOverlay = useMemo(
    () => {
      if (!shownVideo) return null
      const player = shownClip && <ClipPlayer engine={engine} clip={shownClip} playing controls />
      return {
        id: shownVideo.id,
        node: (
          <Suspense fallback={null}>
            <VideoFrame embed={shownVideo.embed} style={{}} onClose={() => setPlaying(null)}>
              {player}
            </VideoFrame>
          </Suspense>
        ),
      }
    },
    [shownVideo, shownClip, engine],
  )

  const inspectorComments = useMemo(() => ({ draft: draftComment, picked: pickedComment, actions: commentActions }), [draftComment, pickedComment, commentActions])

  const inspectorLatest = {
    onInsertImage: () => void insertImage(),
    onInsertTable: insertTable,
    onInsertVideo: insertVideo,
    onInsertClip: insertClip,
    onNewSlide: newSlideMenu,
    onPresent: (from: 'start' | 'slide' | 'presenter') => present(from === 'start' ? 0 : engine.state.active, from === 'presenter'),
    onDeleteSlides: deleteSlides,
    onArrange: arrange,
    onCrop: startCrop,
    onEditImage: (id: string) => editImage(id),
    onPlayVideo: (id: string) => void playVideo(id),
    onOpenExcelModal: () => setExcelModalOpen(true),
    onOpenExcelSource: openExcelSource,
    onOpenMathModal: () => openMathModal(),
    onEditMathModal: (id: string) => openMathModal(Number(id)),
    onEditLayouts: editLayouts,
  }
  const inspectorCbRef = useRef(inspectorLatest)
  inspectorCbRef.current = inspectorLatest
  const inspectorCb = useMemo<DeckInspectorCallbacks>(
    () => ({
      onInsertImage: () => inspectorCbRef.current.onInsertImage(),
      onInsertTable: (r, c) => inspectorCbRef.current.onInsertTable(r, c),
      onInsertVideo: (url) => inspectorCbRef.current.onInsertVideo(url),
      onInsertClip: () => inspectorCbRef.current.onInsertClip(),
      onNewSlide: (anchor) => inspectorCbRef.current.onNewSlide(anchor),
      onPresent: (from) => inspectorCbRef.current.onPresent(from),
      onDeleteSlides: (indexes) => inspectorCbRef.current.onDeleteSlides(indexes),
      onArrange: (how) => inspectorCbRef.current.onArrange(how),
      onCrop: () => inspectorCbRef.current.onCrop(),
      onEditImage: (id) => inspectorCbRef.current.onEditImage(id),
      onPlayVideo: (id) => inspectorCbRef.current.onPlayVideo(id),
      onOpenExcelModal: () => inspectorCbRef.current.onOpenExcelModal(),
      onOpenExcelSource: (link) => inspectorCbRef.current.onOpenExcelSource(link),
      onOpenMathModal: () => inspectorCbRef.current.onOpenMathModal(),
      onEditMathModal: (id) => inspectorCbRef.current.onEditMathModal(id),
      onEditLayouts: () => inspectorCbRef.current.onEditLayouts(),
    }),
    [],
  )

  const barLatest = {
    go,
    zoomStep,
    toggleNotes,
    present: (index: number) => present(index),
  }
  const barCbRef = useRef(barLatest)
  barCbRef.current = barLatest
  const barCb = useMemo<DeckCanvasBarCallbacks>(
    () => ({
      go: (index) => barCbRef.current.go(index),
      zoomStep: (dir) => barCbRef.current.zoomStep(dir),
      toggleNotes: () => barCbRef.current.toggleNotes(),
      present: (index) => barCbRef.current.present(index),
    }),
    [],
  )

  const onDesigns = useEngineSelector(engine, (e) => e.onDesigns, false)
  // Without a slide to go on, they open.
  usePictureDrops(() => stageRef.current, (...drop) => void dropImages(...drop), hasSlides || onDesigns, '.sc-slide')
  const strips = useMemo(() => ({ onSelect: (index: number) => designCb.current.go(index), onMenu: (index: number, x: number, y: number) => designCb.current.designMenu(index, x, y) }), [])
  const left = onDesigns ? (
    <Section title="Layouts" actions={<Button onClick={leaveLayouts}>Done</Button>}>
      <LayoutSidebar engine={engine} {...strips} />
    </Section>
  ) : (
    <Section
      title="Slides"
      actions={
        <IconButton
          label="New slide"
          size="sm"
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            inspectorCb.onNewSlide({ x: r.left, y: r.bottom + 4 })
          }}
        >
          <Plus size={14} />
        </IconButton>
      }
    >
      <DeckSidebar engine={engine} picked={picked} renaming={renaming} callbacks={strip} />
    </Section>
  )

  return (
    <Workbench
      tab={tab}
      left={left}
      leftFooter={hasSlides && !onDesigns ? <DeckFooterCount engine={engine} /> : undefined}
      right={<DeckInspector engine={engine} tabId={tab.id} picked={picked} excelLinks={excelLinks} callbacks={inspectorCb} comments={inspectorComments} animating={animating} />}
    >
      <div className={`deck-stage ${crop ? 'cropping' : ''}`} ref={stageRef}>
        <SlideCanvas
          engine={engine}
          scale={scale}
          padding={40}
          active={active}
          onContextMenu={canvasCb.onContextMenu}
          viewportRef={viewportRef}
          wrapperRef={wrapperRef}
          onPixelScale={onPixelScale}
          onOpenFrame={canvasCb.onOpenFrame}
          frameOverlay={frameOverlay}
          comments={onDesigns ? undefined : commentMarks}
          over={!onDesigns && (animated || animatingNow.drawing) ? overSlide : undefined}
        />
      </div>
      {notesOpen && !onDesigns && <DeckNotesPane engine={engine} finish={finishNotes} found={foundInNotes} />}
      <FindBar
        open={!!findOpen}
        replacing={findOpen === 'replace'}
        onClose={() => setFindOpen(false)}
        onQuery={(q) => runFind(q)}
        onReplace={replaceCurrent}
        onReplaceAll={replaceAll}
        onNext={() => stepFind(1)}
        onPrev={() => stepFind(-1)}
        count={matches.length}
        current={matchIndex}
        placeholder="Find in slides"
      />
      <DeckCanvasBar engine={engine} scale={scale} notesOpen={notesOpen} callbacks={barCb} />
      {menu && <PopoverMenu anchor={menu} items={menu.items} onClose={() => setMenu(null)} />}
      {crop && <CropOverlay src={crop.src} frame={crop.frame} image={crop.image} onDone={endCrop} onCancel={() => endCrop()} />}
      <LinkExcelModal open={excelModalOpen} onClose={() => setExcelModalOpen(false)} controller={excelLinks} targetLabel="Slides" />
      {mathModal && (
        <Suspense fallback={null}>
          <LatexMathModal
            open
            mode={mathModal.mode}
            targetLabel="Slides"
            initialSpec={mathModal.initialSpec}
            onClose={() => setMathModal(null)}
            onCommit={({ spec, omml, linear, fingerprint, width, height }) => {
              const tag = encodeLatexTag(spec, { width, height, fingerprint })
              if (mathModal.mode === 'edit' && mathModal.frameId != null) {
                engine.updateMath(mathModal.frameId, tag, omml, linear, width, height)
              } else if (mathModal.mode === 'insert' || !engine.run<boolean>({ cmd: 'updateEquation', was: mathModal.inText, omml, display: spec.display })) {
                // Also what was typed for one that someone changed or deleted meanwhile.
                engine.insertMath(tag, omml, linear, width, height)
              }
            }}
          />
        </Suspense>
      )}
      {presenting !== null && (
        <Suspense fallback={null}>
          <PresentMode
            engine={engine}
            startIndex={presenting.from}
            presenter={presenting.presenter}
            audience={presenting.audience}
            onExit={(last) => {
              setPresenting(null)
              go(last)
            }}
          />
        </Suspense>
      )}
    </Workbench>
  )
}

const DeckSidebar = memo(function DeckSidebar({
  engine,
  picked,
  renaming,
  callbacks,
}: {
  engine: SlidesEngine
  picked: readonly string[]
  renaming: string | null
  callbacks: Pick<ComponentProps<typeof SlideStrip>, 'onSelect' | 'onSelectSection' | 'onMove' | 'onMoveSection' | 'onRename' | 'onMenu' | 'onSectionMenu' | 'onDelete'>
}) {
  const snap = useEngineSelector(engine, (e) => ({ slides: e.slides, sections: e.sections, activeIndex: e.state.active }), null)!
  const selectedSlides = useMemo(() => computeSelectedSlides(picked, snap.slides, snap.activeIndex), [picked, snap.slides, snap.activeIndex])
  return <SlideStrip engine={engine} slides={snap.slides} sections={snap.sections} activeIndex={snap.activeIndex} selected={selectedSlides} renaming={renaming} {...callbacks} />
})

const LayoutSidebar = memo(function LayoutSidebar({ engine, ...callbacks }: Pick<ComponentProps<typeof DesignStripType>, 'engine' | 'onSelect' | 'onMenu'>) {
  const snap = useEngineSelector(engine, (e) => ({ designs: e.designs, activeIndex: e.state.active }), null)!
  return (
    <Suspense fallback={null}>
      <DesignStrip engine={engine} {...snap} {...callbacks} />
    </Suspense>
  )
})

const DeckFooterCount = memo(function DeckFooterCount({ engine }: { engine: SlidesEngine }) {
  const count = useEngineSelector(engine, (e) => e.slides.length, 0)
  return <span>{count === 1 ? '1 slide' : `${count} slides`}</span>
})

const DeckNotesPane = memo(function DeckNotesPane({ engine, finish, found }: { engine: SlidesEngine; finish: MutableRefObject<() => void>; found: { slide?: string; query: string } | null }) {
  const snap = useEngineSelector(
    engine,
    (e) => {
      const s = e.slides[e.state.active]
      return s ? { activeIndex: e.state.active, id: s.id, notes: s.notes } : null
    },
    null,
  )
  if (!snap) return null
  return <NotesPane key={snap.id} slide={snap} onChange={(text) => engine.run({ cmd: 'notes', index: snap.activeIndex, text })} finish={finish} found={found?.slide === snap.id ? found : null} />
})

interface DeckCanvasBarCallbacks {
  go: (index: number) => void
  zoomStep: (dir: 'in' | 'out' | 'fit' | 'reset') => void
  toggleNotes: () => void
  present: (index: number) => void
}

const DeckCanvasBar = memo(function DeckCanvasBar({
  engine,
  scale,
  notesOpen,
  callbacks,
}: {
  engine: SlidesEngine
  scale: number
  notesOpen: boolean
  callbacks: DeckCanvasBarCallbacks
}) {
  const snap = useEngineSelector(
    engine,
    (e) => ({
      canUndo: e.state.canUndo,
      canRedo: e.state.canRedo,
      activeIndex: e.onDesigns ? e.state.active - DESIGNS : e.state.active,
      count: e.onDesigns ? e.designs.length : e.slides.length,
      first: e.onDesigns ? DESIGNS : 0,
    }),
    null,
  )!
  if (snap.count === 0) return null
  return (
    <CanvasBar>
      <UndoRedoButtons canUndo={snap.canUndo} canRedo={snap.canRedo} onUndo={() => engine.run({ cmd: 'undo' })} onRedo={() => engine.run({ cmd: 'redo' })} />
      <span className="sep" />
      <IconButton label={snap.first ? 'Previous layout' : 'Previous slide'} size="sm" disabled={snap.activeIndex === 0} onClick={() => callbacks.go(snap.first + snap.activeIndex - 1)}>
        <ChevronLeft size={14} />
      </IconButton>
      <span className="readout">
        {snap.activeIndex + 1} / {snap.count}
      </span>
      <IconButton label={snap.first ? 'Next layout' : 'Next slide'} size="sm" disabled={snap.activeIndex >= snap.count - 1} onClick={() => callbacks.go(snap.first + snap.activeIndex + 1)}>
        <ChevronRight size={14} />
      </IconButton>
      <span className="sep" />
      <PageColorsButton />
      <ZoomControls
        zoom={scale}
        canZoomOut={scale > ZOOM_STEPS[0] + 0.001}
        canZoomIn={scale < ZOOM_STEPS[ZOOM_STEPS.length - 1] - 0.001}
        onZoomOut={() => callbacks.zoomStep('out')}
        onZoomIn={() => callbacks.zoomStep('in')}
        onReset={() => callbacks.zoomStep('fit')}
      />
      <span className="sep" />
      {!snap.first && (
        <IconButton label={withKeys(notesOpen ? 'Hide speaker notes' : 'Show speaker notes', 'pptx.notes')} size="sm" active={notesOpen} onClick={callbacks.toggleNotes}>
          <StickyNote size={14} />
        </IconButton>
      )}
      <IconButton label={withKeys('Present', 'pptx.present')} size="sm" onClick={() => callbacks.present(snap.first + snap.activeIndex)}>
        <Play size={14} />
      </IconButton>
    </CanvasBar>
  )
})

interface DeckInspectorCallbacks {
  onInsertImage: () => void
  onInsertTable: (rows: number, cols: number) => void
  onInsertVideo: (url: string) => Promise<boolean>
  onInsertClip: () => Promise<boolean>
  onNewSlide: (anchor: { x: number; y: number }) => void
  onPresent: (from: 'start' | 'slide' | 'presenter') => void
  onDeleteSlides: (indexes: readonly number[]) => void
  onArrange: (how: Restack) => void
  onCrop: () => void
  onEditImage: (id: string) => void
  onPlayVideo: (id: string) => void
  onOpenExcelModal: () => void
  onOpenExcelSource: (link: ExcelLink) => void
  onOpenMathModal: () => void
  onEditMathModal: (id: string) => void
  onEditLayouts: () => void
}

const DeckInspector = memo(function DeckInspector({
  engine,
  tabId,
  picked,
  excelLinks,
  callbacks,
  comments,
  animating,
}: {
  engine: SlidesEngine
  tabId: string
  picked: readonly string[]
  excelLinks: ReturnType<typeof useExcelLinks>
  callbacks: DeckInspectorCallbacks
  comments: ComponentProps<typeof Inspector>['comments']
  animating: ComponentProps<typeof Inspector>['animating']
}) {
  const snap = useEngineSelector(
    engine,
    (e) => {
      const frames = e.state.frames
      return {
        slides: frames.length === 0 ? e.slides : null,
        hasSlides: e.slides.length > 0,
        activeIndex: e.state.active,
        elements: e.elements,
        selectedIds: frames,
        // Its data isn't in the elements, so a change to only that shows too.
        chart: frames.length === 1 && e.elements.some((el) => el.id === frames[0] && el.type === 'chart') ? e.chartInfo(e.state.active, Number(frames[0])) : null,
        restack: e.state.restack,
        layouts: e.layouts,
        designs: e.designs,
        theme: e.theme,
        width: e.width,
        height: e.height,
        firstNumber: e.firstNumber,
        footersOnTitles: e.footersOnTitles,
      }
    },
    null,
  )!
  const slides = snap.slides ?? engine.slides
  const selectedSlides = useMemo(() => computeSelectedSlides(picked, slides, snap.activeIndex), [picked, slides, snap.activeIndex])
  const selectedElement = snap.selectedIds.length === 1 ? (snap.elements.find((e) => e.id === snap.selectedIds[0]) ?? null) : null
  const deck: Deck = {
    engine,
    slides,
    activeIndex: snap.activeIndex,
    elements: snap.elements,
    selectedSlides,
    selectedIds: snap.selectedIds,
    selectedElement,
  }
  const tabbed = useTabbedSidebars()
  const canArrange = (how: Restack) => snap.restack.includes(how)
  const inspecting = {
    deck,
    tabId,
    onInsertImage: callbacks.onInsertImage,
    onInsertTable: callbacks.onInsertTable,
    onInsertVideo: callbacks.onInsertVideo,
    onInsertClip: callbacks.onInsertClip,
    onNewSlide: callbacks.onNewSlide,
    onPresent: callbacks.onPresent,
    onDeleteSlides: callbacks.onDeleteSlides,
    onArrange: callbacks.onArrange,
    canArrange,
    onCrop: croppable(selectedElement, snap.selectedIds.length) ? callbacks.onCrop : null,
    onEditImage: callbacks.onEditImage,
    onPlayVideo: callbacks.onPlayVideo,
    excelLinks,
    onOpenExcelModal: callbacks.onOpenExcelModal,
    onOpenExcelSource: callbacks.onOpenExcelSource,
    onOpenMathModal: callbacks.onOpenMathModal,
    onEditMathModal: callbacks.onEditMathModal,
    onEditLayouts: callbacks.onEditLayouts,
    comments,
    animating,
  }
  return tabbed ? (
    <Suspense fallback={null}>
      <TabbedInspector {...inspecting} />
    </Suspense>
  ) : (
    <Inspector {...inspecting} />
  )
})

/** Zoom levels for the buttons and keys, relative to fitting the slide in the window. */
const ZOOM_STEPS = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4]

/** Typing somewhere: a text box, a field, or text being edited on the slide. */
function isTextTarget(target: EventTarget | null) {
  const el = target instanceof HTMLElement ? target : null
  return !!el && !el.closest('[data-engine-input]') && (el.isContentEditable || !!el.closest('input, textarea, select'))
}

/** Render every visible slide into the print root, a page each, turned as the slides are, then print. */
async function printSlides(engine: SlidesEngine) {
  endTextEditing(engine)
  await engine.outlined()
  if (engine.disposed) return
  // Snapshot every visible slide once, preload media for that exact snapshot, and render the
  // preloaded snapshot directly (caching back into `engine` only for unchanged slides).
  const painted = await engine.drawWhole(
    () => engine.slides.flatMap((s, i) => (s.hidden ? [] : [{ id: s.id, revision: s.revision, items: engine.paintItems(i) }])),
    { outlines: true },
  )
  // Keep all printed slides' media URLs pinned across the whole print batch so earlier slides aren't evicted before print mounts them.
  const pages = await engine.media.withPinnedAsync(async () => {
    for (const { items } of painted) {
      // The tab closed meanwhile: its document is gone.
      if (engine.media.disposed) return null
      await engine.media.loadAll(items)
    }
    if (engine.media.disposed) return null
    const liveIndexById = new Map<string, number>()
    for (const [i, s] of engine.slides.entries()) liveIndexById.set(s.id, i)
    return painted.map((entry) => {
      const liveIdx = liveIndexById.get(entry.id) ?? -1
      const html = engine.cacheHtml(liveIdx, entry.items, { id: entry.id, revision: entry.revision })
      return { id: entry.id, revision: entry.revision, html }
    })
  })
  if (!pages) return
  const root = document.getElementById('print-root')!
  const portrait = engine.height > engine.width
  root.innerHTML = `<style>@page { size: ${portrait ? 'portrait' : 'landscape'}; margin: 0.4in; }</style>`
  const host = document.createElement('div')
  root.appendChild(host)
  // Fits Letter and A4 inside the margins.
  const [long, short] = [10 * 96, 7.4 * 96]
  const scale = Math.min((portrait ? short : long) / engine.width, (portrait ? long : short) / engine.height)
  const width = engine.width * scale
  const reactRoot = createRoot(host)
  reactRoot.render(
    <>
      {pages.map((p) => (
        <div key={p.id} className="print-page pptx-print-page">
          <div className="slide-preview" style={{ width, height: engine.height * scale }}>
            <div className="slide-surface" style={{ width: engine.width, height: engine.height, transform: `scale(${scale})` }} dangerouslySetInnerHTML={{ __html: p.html }} data-revision={p.revision} />
          </div>
        </div>
      ))}
    </>,
  )
  await new Promise((r) => setTimeout(r, 400))
  await Promise.all(Array.from(root.querySelectorAll('img')).map((img) => img.decode().catch(() => {})))
  const { schedulePrintCleanup } = await import('../../lib/print')
  schedulePrintCleanup(() => reactRoot.unmount())
  window.print()
}
