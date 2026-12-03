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
  Group,
  Minus,
  MoveDown,
  MoveUp,
  Play,
  Plus,
  Redo2,
  Scissors,
  SendToBack,
  Sigma,
  StickyNote,
  Trash2,
  Undo2,
  Ungroup,
  ZoomIn,
  ZoomOut,
} from 'lucide-react'
import { lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type CSSProperties } from 'react'
import { createRoot } from 'react-dom/client'
import type { EditorProps } from '../../App'
import type { Rect } from '../../components/CropOverlay'
import { CropOverlay } from '../../components/CropOverlay'
import { FindBar, Workbench, formatZoom } from '../../components/Workbench'
import type { MenuEntry } from '../../components/ui'
import { CenterState, IconButton, PopoverMenu } from '../../components/ui'
import type { Element } from '../../engine/slides/engine'
import { SlidesEngine } from '../../engine/slides/engine'
import { SlideCanvas, SLIDES_CLIPBOARD, toggleText } from '../../engine/slides/SlideCanvas'
import { SlideImage } from '../../engine/slides/SlideImage'
import { shrinkPicture } from '../../lib/pictures'
import { usePinchZoom } from '../../lib/pinch'
import * as platform from '../../lib/platform'
import { keysFor, withKeys } from '../../state/shortcuts'
import { registerEditor, useWorkspace } from '../../state/workspace'
import { documentFailed, documentReady } from '../../lib/analytics/documents'
import { setOrientation } from '../../mobile/native'
import { setHistory } from '../../mobile/store'
import { LinkExcelModal } from '../../links/LinkExcelModal'
import type { ExcelLink, LinkedDocumentTarget } from '../../links/excelLinks'
import { findOpenWorkbook, useExcelLinks } from '../../links/excelLinks'
const LatexMathModal = lazy(() => import('../../math/LatexMathModal').then((m) => ({ default: m.LatexMathModal })))

import type { LatexMathSpec } from '../../math/latexTag'
import { encodeLatexTag, parseLatexTag } from '../../math/latexTag'
import { itemsContainLatex, loadLatexMath } from '../../math/lazyLatex'
import type { Restack } from './arrange'
import { Inspector } from './Inspector'
import { phoneMenu } from '../phoneMenu'
import { NotesDialog, NotesPane } from './Notes'
import { PhoneSlides, useLandscape } from './PhoneSlides'
import { PresentMode } from './PresentMode'
import type { PickMode } from './SlideStrip'
import { SlideStrip } from './SlideStrip'
import { NEW_SLIDE_TEMPLATES, templateLabel } from './templates'
import type { Deck } from './types'
import { parseVideoLink, videoPoster } from './video'
import { VideoFrame } from './VideoFrame'
import './pptx.css'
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
  }, [tab.bytes])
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

function DeckEditor({ tab, active, engine }: EditorProps & { engine: SlidesEngine }) {
  useSyncExternalStore(engine.subscribe, engine.getTick)
  const slides = engine.slides
  const st = engine.state
  const activeIndex = st.active
  const markDirty = useWorkspace((s) => s.markDirty)
  const [menu, setMenu] = useState<{ x: number; y: number; align?: 'end'; items: MenuEntry[]; opener?: HTMLButtonElement } | null>(null)
  const [mathModal, setMathModal] = useState<{ mode: 'insert' | 'edit'; frameId?: number; initialSpec: LatexMathSpec } | null>(null)
  const [presenting, setPresenting] = useState<number | null>(null)
  const [findOpen, setFindOpen] = useState<false | 'find' | 'replace'>(false)
  const [matches, setMatches] = useState<{ slide: number; id: string }[]>([])
  const [matchIndex, setMatchIndex] = useState(0)
  const [wideScale, setWideScale] = useState(1)
  const [portraitScale, setPortraitScale] = useState(1)
  const landscape = useLandscape()
  const portrait = platform.isMobile && !landscape
  const scale = portrait ? portraitScale : wideScale
  const setScale = portrait ? setPortraitScale : setWideScale
  const zoomed = scale > 1.001
  const formatOpen = useWorkspace((s) => !!s.rightOpen.pptx)
  const scaleRef = useRef(scale)
  scaleRef.current = scale
  const stageRef = useRef<HTMLDivElement>(null)
  const viewportRef = useRef<HTMLDivElement | null>(null)
  const wrapperRef = useRef<HTMLDivElement | null>(null)
  const pixelScale = useRef(1)
  const previousZoom = useRef<{ x: number; y: number; scale: number; selection: string } | null>(null)
  const activeSlideId = slides[activeIndex]?.id
  /** Frames copied here, for the menu's Paste. */
  const copied = useRef<string | null>(null)

  useLayoutEffect(() => {
    previousZoom.current = null
    setPortraitScale(1)
  }, [activeSlideId])

  // ── An iPhone turns sideways for a presentation in front, and follows the phone again after.
  useEffect(() => {
    if (!platform.isMobile || !active) return
    setOrientation('landscape')
    return () => setOrientation('auto')
  }, [active])

  // Upright sheets cover the foot of the stage. Measure the cover so the slide fits above it.
  useEffect(() => {
    const stage = stageRef.current
    if (!portrait || !stage) return
    const shell = stage.closest('.m-shell')
    const bench = stage.closest('.workbench')
    let panel: globalThis.Element | null = null
    let frame = 0
    const measure = () => {
      frame = 0
      const open = shell?.hasAttribute('data-sheet') ? (bench?.querySelector(':scope > .pane.right, :scope > .pane.left') ?? document.querySelector('.share-panel')) : null
      if (open !== panel) {
        if (panel) sizes.unobserve(panel)
        panel = open
        if (panel) sizes.observe(panel)
      }
      const top = panel?.getBoundingClientRect().top ?? innerHeight
      const cover = panel ? Math.max(0, Math.ceil(stage.getBoundingClientRect().bottom - top)) : 0
      if (cover) {
        stage.dataset.sheet = ''
        stage.style.setProperty('--deck-cover', `${cover}px`)
      } else if (stage.hasAttribute('data-sheet')) {
        delete stage.dataset.sheet
        stage.style.removeProperty('--deck-cover')
      }
    }
    const schedule = () => {
      if (!frame) frame = requestAnimationFrame(measure)
    }
    const sizes = new ResizeObserver(schedule)
    sizes.observe(stage)
    // A sheet opens or closes (the shell's data-sheet), or one sheet takes another's place.
    const changes = new MutationObserver(schedule)
    if (shell) changes.observe(shell, { attributes: true, attributeFilter: ['data-sheet'] })
    if (bench) changes.observe(bench, { childList: true })
    measure()
    return () => {
      cancelAnimationFrame(frame)
      sizes.disconnect()
      changes.disconnect()
      delete stage.dataset.sheet
      stage.style.removeProperty('--deck-cover')
    }
  }, [portrait])

  // ── Unsaved changes follow the engine's history.
  useEffect(() => {
    // Notes and transitions can change without invalidating a slide's drawing revision, so this
    // follows the whole slide list's version.
    let revision = engine.slidesVersion
    let dirty = engine.state.dirty
    if (platform.isMobile) setHistory(tab.id, engine.state)
    const unsubscribe = engine.subscribe(() => {
      if (platform.isMobile) setHistory(tab.id, engine.state)
      const next = engine.slidesVersion
      if (next !== revision || engine.state.dirty !== dirty) {
        revision = next
        dirty = engine.state.dirty
        markDirty(tab.id, dirty)
      }
    })
    return () => {
      unsubscribe()
      if (platform.isMobile) setHistory(tab.id, null)
    }
  }, [engine, markDirty, tab.id])

  // ── Slides picked in the sidebar, by id so they survive moves. The active slide is always picked.
  const [picked, setPicked] = useState<string[]>([])
  const pickAnchor = useRef(0)
  const selectedSlides = useMemo(() => {
    const ids = new Set(picked)
    const out = slides.flatMap((s, i) => (ids.has(s.id) ? [i] : []))
    return out.includes(activeIndex) ? out : [activeIndex]
  }, [picked, slides, activeIndex])
  const go = (index: number) => engine.run({ cmd: 'setActive', index })
  const pickSlide = (index: number, mode: PickMode) => {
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
  const deleteSlides = (indexes: readonly number[]) => {
    if (!indexes.length) return
    setPicked([])
    engine.run({ cmd: 'deleteSlides', indexes: [...indexes] })
  }

  const elements = engine.elements
  const selectedIds = st.frames
  const selectedElement = selectedIds.length === 1 ? (elements.find((e) => e.id === selectedIds[0]) ?? null) : null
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
    }),
    [engine],
  )
  const excelLinks = useExcelLinks(excelTarget, tab.bytes, () => markDirty(tab.id, true))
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
  const [playing, setPlaying] = useState<{ slide: string; id: string; url: string; embed: string } | null>(null)
  const playVideo = (id: string) => {
    const url = engine.elements.find((x) => x.id === id)?.link?.url
    const video = url ? parseVideoLink(url) : null
    const slide = engine.slides[engine.state.active]?.id
    if (!url || !video || video.provider === 'other' || !slide || engine.state.frames.join() !== id) return false
    setPlaying({ slide, id, url, embed: video.embedUrl })
    return true
  }
  const shownVideo =
    playing && presenting === null && slides[activeIndex]?.id === playing.slide && selectedElement?.id === playing.id && selectedElement.link?.url === playing.url ? playing : null
  useEffect(() => {
    if (playing && !shownVideo) setPlaying(null)
  }, [playing, shownVideo])

  // ── Cropping the selected picture, on the slide.
  const [crop, setCrop] = useState<{ el: Element; src: string; frame: Rect; image: Rect } | null>(null)
  const croppable = (el: Element | null, count: number) => !!el && count === 1 && el.type === 'image' && !el.rotation && !el.flipHorizontal && !el.flipVertical
  const startCrop = () => {
    const el = selectedElement
    const slide = wrapperRef.current?.getBoundingClientRect()
    if (!el || !slide || !el.media || !croppable(el, selectedIds.length)) return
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
  const deck: Deck = { engine, slides, activeIndex, elements, selectedSlides, selectedIds, selectedElement }
  const deckRef = useRef(deck)
  deckRef.current = deck

  // Trackpad pinch / ⌘-scroll zoom with a live preview, committed when the gesture ends.
  usePinchZoom(stageRef, {
    getZoom: () => scaleRef.current,
    setZoom: (z) => setScale(z),
    commit: (z, anchor) => zoomAround(() => setScale(z), anchor),
    target: () => wrapperRef.current,
    min: platform.isMobile ? 1 : 0.25,
    max: 4,
  })

  /**
   * Zoom while keeping one point of the slide where it is on screen: the pointer for a pinch,
   * the middle of the view for buttons and keys.
   */
  const zoomAround = (apply: () => void, at?: { x: number; y: number }, center?: { x: number; y: number }) => {
    const viewport = viewportRef.current
    const wrapper = wrapperRef.current
    if (!viewport || !wrapper) return apply()
    const view = viewport.getBoundingClientRect()
    const before = wrapper.getBoundingClientRect()
    const point = at ?? { x: view.left + view.width / 2, y: view.top + view.height / 2 }
    const fx = center?.x ?? (point.x - before.left) / before.width
    const fy = center?.y ?? (point.y - before.top) / before.height
    const slide = engine.state.active
    apply()
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (center && slide !== engine.state.active) return
        const after = wrapper.getBoundingClientRect()
        const currentView = center ? viewport.getBoundingClientRect() : view
        const x = center ? currentView.left + currentView.width / 2 : point.x
        const y = center ? currentView.top + currentView.height / 2 : point.y
        viewport.scrollLeft += after.left + fx * after.width - x
        viewport.scrollTop += after.top + fy * after.height - y
      }),
    )
  }

  const toggleEditZoom = () => {
    const viewport = viewportRef.current?.getBoundingClientRect()
    const slide = wrapperRef.current?.getBoundingClientRect()
    const selection = st.frames.join(',')
    if (zoomed) {
      if (viewport && slide?.width && slide.height) {
        previousZoom.current = {
          x: (viewport.left + viewport.width / 2 - slide.left) / slide.width,
          y: (viewport.top + viewport.height / 2 - slide.top) / slide.height,
          scale,
          selection,
        }
      }
      setScale(1)
      return
    }
    const remembered = previousZoom.current
    const next = remembered?.scale ?? 1.7
    const box = st.boxes[0]
    // With nothing selected, start at the slide's leading edge, where the text often begins.
    const leading = viewport && slide?.width ? Math.min(0.5, viewport.width / (slide.width * next * 2)) : 0.5
    let center = remembered ?? { x: leading, y: 0.5 }
    if (box && selection !== remembered?.selection) {
      center = { x: (box.x + box.w / 2) / engine.width, y: (box.y + box.h / 2) / engine.height }
      // A text box can span the slide even if its writing is short and left-aligned.
      const runs = wrapperRef.current?.querySelectorAll(`.slide-surface > .gr[data-id="${CSS.escape(st.frames[0])}"] span`)
      if (slide && viewport && runs?.length) {
        const text = Array.from(runs).filter((run) => run.textContent?.trim()).map((run) => run.getBoundingClientRect())
        if (text.length) {
          const left = Math.min(...text.map((rect) => rect.left))
          const right = Math.max(...text.map((rect) => rect.right))
          const focus = left + Math.min(right - left, (viewport.width - 32) / next) / 2
          center = { x: (focus - slide.left) / slide.width, y: center.y }
        }
      }
    }
    zoomAround(() => setScale(next), undefined, center)
  }
  const editZoomRef = useRef(toggleEditZoom)
  editZoomRef.current = toggleEditZoom

  useLayoutEffect(() => {
    const text = st.text
    if (!portrait || !st.editing || !text || scaleRef.current > 1.001) return
    const x = text.x + (text.caret?.[0] ?? text.w / 2)
    const y = text.y + (text.caret?.[1] ?? text.h / 2)
    zoomAround(() => setScale(1.7), undefined, { x: x / engine.width, y: y / engine.height })
    // Entering text edit magnifies the caret once. The user can still fit or pinch while typing.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [st.editing])

  const zoomStep = (dir: 'in' | 'out' | 'fit' | 'reset') => {
    if (dir === 'fit' || dir === 'reset') return setScale(1)
    const s = scaleRef.current
    const next = dir === 'in' ? ZOOM_STEPS.find((z) => z > s + 0.001) : [...ZOOM_STEPS].reverse().find((z) => z < s - 0.001 && (!platform.isMobile || z >= 1))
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

  // Pasting an image anywhere in the deck (not in a text field) puts it on the slide.
  const addImagesRef = useRef(addImages)
  addImagesRef.current = addImages
  useEffect(() => {
    if (!active) return
    const onPaste = (e: ClipboardEvent) => {
      if (isTextTarget(e.target) || document.querySelector('.present')) return
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith('image/'))
      if (!files.length) return
      e.preventDefault()
      e.stopImmediatePropagation()
      void addImagesRef.current(files)
    }
    window.addEventListener('paste', onPaste, true)
    return () => window.removeEventListener('paste', onPaste, true)
  }, [active])

  // ── Arranging objects
  const arrange = (how: Restack) => {
    if (deckRef.current.selectedIds.length) engine.run({ cmd: 'restack', how })
  }
  const canArrange = (how: Restack) => st.restack.includes(how)

  const insertTable = (rows: number, cols: number) => engine.run({ cmd: 'insertTable', rows, cols })

  const insertVideo = async (raw: string) => {
    const link = parseVideoLink(raw)
    if (!link) {
      await platform.showError('That doesn’t look like a video link. Paste a YouTube or Vimeo address.')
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

  const newSlideMenu = (anchor: { x: number; y: number; align?: 'end'; opener?: HTMLButtonElement }) => {
    const after = deckRef.current.activeIndex
    const themed = engine.layouts.length > 1 && engine.layouts.some((layout) => layout.path.startsWith('ppt/writan-design/') && !layout.path.startsWith('ppt/writan-design/default/'))
    const items: MenuEntry[] = themed ? [] : NEW_SLIDE_TEMPLATES.map((id) => ({ label: templateLabel(id), onSelect: () => engine.run({ cmd: 'addTemplate', after, template: id }) }))
    // A phone's menu would run off the screen with both lists: the templates are enough there.
    if (engine.layouts.length > 1 && !(platform.isMobile && items.length)) {
      const layouts = engine.layouts.filter((l) => !l.path.startsWith('ppt/writan-design/default/'))
      layouts.forEach((l, i) => items.push({ label: l.name, separatorBefore: !themed && i === 0, onSelect: () => engine.run({ cmd: 'addSlide', after, layout: l.path }) }))
    }
    if (anchor.opener) {
      const layout = engine.slides[after]?.layout ?? null
      if (items.length) items[0] = { ...items[0], separatorBefore: true }
      items.unshift({ label: 'Same layout', onSelect: () => engine.run({ cmd: 'addSlide', after, layout }) })
    }
    setMenu({ ...anchor, items })
  }

  const addSlideFromStrip = (button: HTMLButtonElement) => {
    const { left, right, top, bottom } = button.getBoundingClientRect()
    newSlideMenu({
      x: landscape ? left : right,
      y: landscape ? bottom + 4 : top - 4,
      align: landscape ? undefined : 'end',
      opener: button,
    })
  }

  const slideMenu = (index: number, x: number, y: number) => {
    const group = selectedSlides.includes(index) && selectedSlides.length > 1 ? selectedSlides : null
    if (group) {
      const allHidden = group.every((i) => slides[i]?.hidden)
      setMenu({
        x,
        y,
        items: [
          { label: `Duplicate ${group.length} slides`, icon: <Copy size={14} />, onSelect: () => engine.run({ cmd: 'duplicateSlides', indexes: group }) },
          { label: allHidden ? 'Show in slideshow' : 'Hide in slideshow', icon: <EyeOff size={14} />, onSelect: () => engine.run({ cmd: 'toggleHidden', indexes: group }) },
          { label: `Delete ${group.length} slides`, icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => deleteSlides(group) },
        ],
      })
      return
    }
    setMenu({
      x,
      y,
      items: [
        ...(!platform.isMobile ? [{
          label: 'New slide after',
          icon: <Plus size={14} />,
          onSelect: () => {
            // New slides go after the current one.
            go(index)
            newSlideMenu({ x, y })
          },
        }] : []),
        { label: 'Duplicate slide', icon: <Copy size={14} />, onSelect: () => engine.run({ cmd: 'duplicateSlides', indexes: [index] }) },
        { label: slides[index]?.hidden ? 'Show in slideshow' : 'Hide in slideshow', icon: <EyeOff size={14} />, onSelect: () => engine.run({ cmd: 'toggleHidden', indexes: [index] }) },
        ...(index > 0 ? [{ label: 'Move up', icon: <ArrowUp size={14} />, onSelect: () => engine.run({ cmd: 'moveSlide', from: index, to: index - 1 }) }] : []),
        ...(index < slides.length - 1 ? [{ label: 'Move down', icon: <ArrowDown size={14} />, onSelect: () => engine.run({ cmd: 'moveSlide', from: index, to: index + 1 }) }] : []),
        { label: 'Delete slide', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => deleteSlides([index]) },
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
      return false
    }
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

  const openFrame = (id: string) => {
    // A phone leaves LaTeX to the computer; the equation stays on the slide as it is.
    if (!platform.isMobile && openMathModal(Number(id))) return true
    return playVideo(id)
  }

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
          shortcut: '⌘X',
          onSelect: () => {
            if (copy()) engine.run({ cmd: 'delete' })
          },
        },
        { label: 'Copy', icon: <Copy size={14} />, shortcut: '⌘C', onSelect: copy },
      )
    }
    if (copied.current) items.push({ label: 'Paste', icon: <ClipboardPaste size={14} />, shortcut: '⌘V', onSelect: () => engine.run({ cmd: 'pasteFrames', json: copied.current! }) })
    if (!ids.length) {
      if (items.length) setMenu({ x, y, items })
      return
    }
    const el = ids.length === 1 ? engine.elements.find((e) => e.id === ids[0]) ?? null : null
    if (el?.mathTag && !platform.isMobile) {
      items.push({ label: 'Edit equation', icon: <Sigma size={14} />, onSelect: () => openMathModal(Number(el.id)) })
    }
    items.push({ label: 'Duplicate', icon: <Copy size={14} />, shortcut: keysFor('pptx.duplicate'), onSelect: () => engine.run({ cmd: 'duplicate' }) })
    if (croppable(el, ids.length)) items.push({ label: 'Crop', icon: <Crop size={14} />, onSelect: startCrop })
    if (ids.length > 1) items.push({ label: 'Group', icon: <Group size={14} />, shortcut: keysFor('pptx.group'), separatorBefore: true, onSelect: () => engine.run({ cmd: 'group' }) })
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
      { label: 'Delete', icon: <Trash2 size={14} />, danger: true, separatorBefore: true, onSelect: () => engine.run({ cmd: 'delete' }) },
    )
    setMenu({ x, y, items })
  }

  /** A phone's edit menu over picked frames (SlideCanvas adds Edit Text), as Keynote's. */
  const frameActions = () => [
    {
      label: 'Cut',
      run: () => {
        const frames = engine.doc.copyFrames()
        if (frames === '[]') return
        copied.current = frames
        engine.run({ cmd: 'delete' })
      },
    },
    {
      label: 'Copy',
      run: () => {
        const frames = engine.doc.copyFrames()
        if (frames !== '[]') copied.current = frames
      },
    },
    { label: 'Delete', run: () => engine.run({ cmd: 'delete' }) },
    { label: 'Duplicate', secondary: true, run: () => engine.run({ cmd: 'duplicate' }) },
    ...(copied.current ? [{ label: 'Paste', secondary: true, run: () => engine.run({ cmd: 'pasteFrames', json: copied.current! }) }] : []),
  ]

  // Shortcut actions (see state/shortcuts.ts); they read the deck through refs.
  const arrangeKey = (how: Restack) => {
    if (engine.state.editing || !deckRef.current.selectedIds.length) return false
    arrange(how)
  }
  const textKey = (key: 'b' | 'i' | 'u') => {
    if (!engine.state.editing && !engine.state.frames.length) return false
    toggleText(engine, key)
  }

  // ── Speaker notes
  const [notesOpen, setNotesOpen] = useState(true)
  const [notesDialogOpen, setNotesDialogOpen] = useState(false)
  const activeSlide = slides[activeIndex]
  const saveNotes = (text: string) => {
    const index = engine.slides.findIndex((slide) => slide.id === activeSlideId)
    if (index !== -1) engine.run({ cmd: 'notes', index, text })
  }

  // ── Find across every slide's text.
  const findQuery = useRef('')
  const runFind = (query: string, from?: { index: number; skip: string }) => {
    findQuery.current = query.trim()
    const found = findQuery.current ? engine.run<{ slide: number; id: string }[]>({ cmd: 'find', query: findQuery.current }) : []
    // After a replace, carry on from the same place, past the object just changed.
    let index = 0
    if (from) {
      index = Math.min(from.index, found.length)
      if (found[index]?.id === from.skip) index++
      if (index >= found.length) index = 0
    }
    setMatches(found)
    setMatchIndex(index)
    if (found[index]) goToMatch(found[index])
  }
  const replaceCurrent = (by: string) => {
    const m = matches[matchIndex]
    if (!m || !findQuery.current) return
    engine.run({ cmd: 'replaceMatch', index: matchIndex, text: by })
    runFind(findQuery.current, { index: matchIndex, skip: m.id })
  }
  const replaceAll = (by: string) => {
    if (!matches.length || !findQuery.current) return
    engine.run({ cmd: 'replaceAll', text: by })
    runFind(findQuery.current, { index: 0, skip: '' })
  }
  const goToMatch = (m: { slide: number; id: string }) => {
    go(m.slide)
    engine.run({ cmd: 'selectFrames', ids: [Number(m.id)] })
  }
  const stepFind = (delta: number) => {
    if (!matches.length) return
    const next = (matchIndex + delta + matches.length) % matches.length
    setMatchIndex(next)
    goToMatch(matches[next])
  }

  // ── Shell integration
  useEffect(
    () =>
      registerEditor(tab.id, {
        getRevision: () => engine.slidesVersion,
        getBytes: async () => excelLinksRef.current.writeToBytes(engine.save()),
        markSaved: () => {
          engine.run({ cmd: 'markSaved' })
          markDirty(tab.id, false)
        },
        find: () => setFindOpen('find'),
        replace: () => setFindOpen('replace'),
        zoom: (dir) => zoomStep(dir),
        actions: {
          undo: () => void engine.run({ cmd: 'undo' }),
          redo: () => void engine.run({ cmd: 'redo' }),
          'text.bold': () => textKey('b'),
          'text.italic': () => textKey('i'),
          'text.underline': () => textKey('u'),
          'pptx.new-slide': () => engine.run({ cmd: 'addSlide', after: deckRef.current.activeIndex, layout: null }),
          'pptx.duplicate': () => (deckRef.current.selectedIds.length ? engine.run({ cmd: 'duplicate' }) : engine.run({ cmd: 'duplicateSlides', indexes: [...deckRef.current.selectedSlides] })),
          'pptx.group': () => deckRef.current.selectedIds.length > 1 && (engine.run({ cmd: 'group' }), true),
          'pptx.ungroup': () => deckRef.current.selectedElement?.type === 'group' && (engine.run({ cmd: 'ungroup' }), true),
          'pptx.front': () => arrangeKey('front'),
          'pptx.forward': () => arrangeKey('forward'),
          'pptx.backward': () => arrangeKey('backward'),
          'pptx.back': () => arrangeKey('back'),
          'pptx.notes': () => {
            if (platform.isMobile) setNotesDialogOpen((open) => !open)
            else setNotesOpen((open) => !open)
          },
          'pptx.edit-zoom': () => editZoomRef.current(),
          'pptx.present': () => setPresenting(deckRef.current.activeIndex),
          // The phone's pill: Play, from the slide on screen, as Keynote's.
          present: () => setPresenting(deckRef.current.activeIndex),
          'pptx.present-start': () => setPresenting(0),
          'pptx.math': () => openMathModalRef.current(),
        },
        print: () => printSlides(engine),
      }),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [tab.id, markDirty, engine],
  )

  // The strip's handlers stay the same functions across renders and call the latest ones, so
  // the memoized strip only renders again when the slides or the picked ones change.
  const stripRef = useRef({ pickSlide, slideMenu, addSlideFromStrip, deleteSelected: () => deleteSlides(selectedSlides) })
  stripRef.current = { pickSlide, slideMenu, addSlideFromStrip, deleteSelected: () => deleteSlides(selectedSlides) }
  const strip = useMemo(
    () => ({
      onSelect: (index: number, mode: PickMode) => stripRef.current.pickSlide(index, mode),
      onMove: (from: number, to: number) => engine.run({ cmd: 'moveSlide', from, to }),
      onMenu: (index: number, x: number, y: number) => stripRef.current.slideMenu(index, x, y),
      onDelete: () => stripRef.current.deleteSelected(),
      go: (index: number) => stripRef.current.pickSlide(index, 'only'),
      onNew: (opener: HTMLButtonElement) => stripRef.current.addSlideFromStrip(opener),
    }),
    [engine],
  )
  const phoneSlides = {
    engine,
    slides,
    activeIndex,
    editing: !!st.editing,
    onSelect: strip.go,
    onMenu: strip.onMenu,
    onMove: strip.onMove,
    onNew: strip.onNew,
  }
  const left = platform.isMobile ? null : (
    <SlideStrip
      engine={engine}
      slides={slides}
      activeIndex={activeIndex}
      selected={selectedSlides}
      onSelect={strip.onSelect}
      onMove={strip.onMove}
      onMenu={strip.onMenu}
      onDelete={strip.onDelete}
    />
  )
  const canvas = (
    <SlideCanvas engine={engine} scale={scale} padding={platform.isMobile ? (landscape ? 8 : 16) : 40} topInset={portrait ? 12 : undefined}
      active={active}
      onContextMenu={objectMenu} frameActions={platform.isMobile ? frameActions : undefined} viewportRef={viewportRef} wrapperRef={wrapperRef} onPixelScale={(s) => (pixelScale.current = s)}
      onOpenFrame={openFrame}
      frameOverlay={shownVideo && { id: shownVideo.id, node: <VideoFrame embed={shownVideo.embed} style={{}} onClose={() => setPlaying(null)} /> }}
    />
  )

  return (
    <Workbench
      tab={tab}
      left={left}
      leftFooter={!platform.isMobile && slides.length ? <span>{slides.length === 1 ? '1 slide' : `${slides.length} slides`}</span> : undefined}
      right={
        <Inspector
          deck={deck}
          tabId={tab.id}
          onInsertImage={() => void insertImage()}
          onInsertTable={insertTable}
          onInsertVideo={insertVideo}
          onNewSlide={newSlideMenu}
          onPresent={(fromStart) => setPresenting(fromStart ? 0 : activeIndex)}
          onDeleteSlides={deleteSlides}
          onArrange={arrange}
          canArrange={canArrange}
          onCrop={croppable(selectedElement, selectedIds.length) ? startCrop : null}
          onPlayVideo={(id) => void playVideo(id)}
          excelLinks={excelLinks}
          onOpenExcelModal={() => setExcelModalOpen(true)}
          onOpenExcelSource={openExcelSource}
          onOpenMathModal={() => openMathModal()}
          onEditMathModal={(id) => openMathModal(Number(id))}
        />
      }
    >
      {platform.isMobile ? (
        <div
          className={`deck-stage deck-phone ${crop ? 'cropping' : ''}`}
          ref={stageRef}
          data-zoomed={zoomed || undefined}
        >
          <div className="deck-phone-workspace" style={{ '--deck-ratio': engine.height / engine.width } as CSSProperties}>
            <div className="deck-slide">
              {canvas}
              {activeSlide && !crop && (
                // Keeps the caret in the slide's text, so Fit works while typing.
                <button type="button" className="deck-slide-zoom" aria-label={zoomed ? 'Fit Slide' : 'Zoom In'} onMouseDown={(event) => event.preventDefault()} onClick={toggleEditZoom}>
                  <span>{zoomed ? <ZoomOut size={18} aria-hidden="true" /> : <ZoomIn size={18} aria-hidden="true" />}</span>
                </button>
              )}
            </div>
            <PhoneSlides {...phoneSlides} addOpen={!!menu?.opener} />
            {portrait && activeSlide && !formatOpen && (
              <section className="deck-phone-notes" aria-label="Speaker notes">
                <header>
                  <StickyNote size={15} aria-hidden="true" />
                  <span>Speaker notes</span>
                  <button
                    type="button"
                    className="deck-notes-done"
                    // The textarea keeps focus until the tap lands, so the button is still there for it.
                    onPointerDown={(event) => event.preventDefault()}
                    onClick={(event) => event.currentTarget.closest('.deck-phone-notes')?.querySelector('textarea')?.blur()}
                  >
                    Done
                  </button>
                </header>
                <NotesPane key={activeSlide.id} slide={activeSlide} onChange={saveNotes} mobile />
              </section>
            )}
          </div>
        </div>
      ) : (
        <div className={`deck-stage ${crop ? 'cropping' : ''}`} ref={stageRef}>
          {canvas}
        </div>
      )}
      {notesOpen && !platform.isMobile && slides[activeIndex] && <NotesPane key={slides[activeIndex].id} slide={slides[activeIndex]} onChange={(text) => engine.run({ cmd: 'notes', index: activeIndex, text })} />}
      {platform.isMobile && active && activeSlide && notesDialogOpen && (
        <NotesDialog key={activeSlideId} slide={activeSlide} onChange={saveNotes} onClose={() => setNotesDialogOpen(false)} />
      )}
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
      {slides.length > 0 && !platform.isMobile && (
        <div className="canvas-bar" style={notesOpen ? { bottom: 'calc(var(--notes-h, 120px) + 12px)' } : undefined}>
          <IconButton label="Undo (⌘Z)" size="sm" disabled={!st.canUndo} onClick={() => engine.run({ cmd: 'undo' })}>
            <Undo2 size={14} />
          </IconButton>
          <IconButton label="Redo (⇧⌘Z)" size="sm" disabled={!st.canRedo} onClick={() => engine.run({ cmd: 'redo' })}>
            <Redo2 size={14} />
          </IconButton>
          <span className="sep" />
          <IconButton label="Previous slide" size="sm" disabled={activeIndex === 0} onClick={() => go(activeIndex - 1)}>
            <ChevronLeft size={14} />
          </IconButton>
          <span className="readout">
            {activeIndex + 1} / {slides.length}
          </span>
          <IconButton label="Next slide" size="sm" disabled={activeIndex >= slides.length - 1} onClick={() => go(activeIndex + 1)}>
            <ChevronRight size={14} />
          </IconButton>
          <span className="sep" />
          <IconButton label="Zoom out (⌘−)" size="sm" onClick={() => zoomStep('out')} disabled={scale <= ZOOM_STEPS[0] + 0.001}>
            <Minus size={14} />
          </IconButton>
          <IconButton label="Fit to window (⌘0)" size="sm" className="readout" aria-label={formatZoom(scale)} onClick={() => zoomStep('fit')}>
            {formatZoom(scale)}
          </IconButton>
          <IconButton label="Zoom in (⌘+)" size="sm" onClick={() => zoomStep('in')} disabled={scale >= ZOOM_STEPS[ZOOM_STEPS.length - 1] - 0.001}>
            <Plus size={14} />
          </IconButton>
          <span className="sep" />
          <IconButton label={withKeys(notesOpen ? 'Hide speaker notes' : 'Show speaker notes', 'pptx.notes')} size="sm" active={notesOpen} onClick={() => setNotesOpen(!notesOpen)}>
            <StickyNote size={14} />
          </IconButton>
          <IconButton label={withKeys('Present', 'pptx.present')} size="sm" onClick={() => setPresenting(activeIndex)}>
            <Play size={14} />
          </IconButton>
        </div>
      )}
      {menu && <PopoverMenu anchor={menu} opener={menu.opener} items={phoneMenu(menu.items)} onClose={() => setMenu(null)} />}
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
              } else {
                engine.insertMath(tag, omml, linear, width, height)
              }
            }}
          />
        </Suspense>
      )}
      {presenting !== null && (
        <PresentMode
          engine={engine}
          startIndex={presenting}
          onExit={(last) => {
            setPresenting(null)
            go(last)
          }}
        />
      )}
    </Workbench>
  )
}

/** Zoom levels for the buttons and keys, relative to fitting the slide in the window. */
const ZOOM_STEPS = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4]

/** Typing somewhere: a text box, a field, or text being edited on the slide. */
function isTextTarget(target: EventTarget | null) {
  const el = target instanceof HTMLElement ? target : null
  return !!el && !el.closest('[data-engine-input]') && (el.isContentEditable || !!el.closest('input, textarea, select'))
}

/**
 * Read an image for the slide. One far bigger than the slide could ever show (a phone photo,
 * a Retina screenshot) is scaled down to twice the slide's size, which keeps the slide, its
 * thumbnail and the saved file quick. Smaller ones are kept byte for byte.
 */
async function loadImage(file: File, deck: { width: number; height: number }) {
  const bytes = new Uint8Array(await file.arrayBuffer())
  const type = file.type || 'image/png'
  return (await shrinkPicture(bytes, type, deck.width * 2, deck.height * 2)) ?? { bytes, type, width: 400, height: 300 }
}

/** Render every visible slide into the print root at landscape page size, then print. */
async function printSlides(engine: SlidesEngine) {
  // SlideImage renders straight to HTML, so MathJax must already be loaded before that first
  // render; unlike the editor, this print root does not subscribe and redraw when it arrives.
  if (engine.slides.some((s, i) => !s.hidden && itemsContainLatex(engine.paintItems(i)))) await loadLatexMath()
  // Nor after a metafile or TIFF is converted.
  for (const [i, s] of engine.slides.entries()) {
    // The tab closed meanwhile: its document is gone.
    if (engine.media.disposed) return
    if (!s.hidden) await engine.media.loadAll(engine.paintItems(i))
  }
  if (engine.media.disposed) return
  const root = document.getElementById('print-root')!
  root.innerHTML = '<style>@page { size: landscape; margin: 0.4in; }</style>'
  const host = document.createElement('div')
  root.appendChild(host)
  const width = 10 * 96 // fits Letter and A4 landscape inside the margins
  const reactRoot = createRoot(host)
  reactRoot.render(
    <>
      {engine.slides.map((s, i) =>
        s.hidden ? null : (
          <div key={s.id} className="print-page pptx-print-page">
            <SlideImage engine={engine} index={i} revision={s.revision} width={width} lazy={false} />
          </div>
        ),
      )}
    </>,
  )
  await new Promise((r) => setTimeout(r, 400))
  await Promise.all(Array.from(root.querySelectorAll('img')).map((img) => img.decode().catch(() => {})))
  const { schedulePrintCleanup } = await import('../../lib/print')
  schedulePrintCleanup(() => reactRoot.unmount())
  window.print()
}

export { SLIDES_CLIPBOARD }
