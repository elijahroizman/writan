// The engine measures text through the app: a canvas with the fonts the page draws in, so the
// lines it breaks are the lines that show. Fonts load on first use; when one arrives the engine
// is told to measure again (onFontsChanged).

import './fonts/fonts.css'
import { dateField } from './dates'

const canvas: OffscreenCanvas | HTMLCanvasElement = typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(1, 1) : document.createElement('canvas')
const ctx = canvas.getContext('2d') as OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D
let current = ''
const metricsCache = new Map<string, [number, number, number]>()
/** The same for a 1px font of each face, which the page's rounding to whole pixels leaves alone. */
const exactCache = new Map<string, [number, number, number]>()
// Widths are deterministic for a loaded font, while documents repeat most of their words. Keep
// them across documents too: the Rust engine's cache is per document, so opening a second file
// otherwise pays the same canvas measurements again. Keyed by face -> word (no string concat).
const widthsByFace = new Map<string, { map: Map<string, number>; bytes: number }>()
const fontInfoCache = new Map<string, { faceKey: string; size: number; scale: number; measureFont: string }>()
let lastWidthFont = ''
let lastWidthInfo: { faceKey: string; size: number; scale: number; measureFont: string } | null = null
let lastWidthBucket: { map: Map<string, number>; bytes: number } | null = null
let totalCachedWidths = 0
let totalCachedWidthBytes = 0
const MAX_WIDTH_CACHE = 50_000
const MAX_WIDTH_BYTES = 8 * 1024 * 1024
const MAX_META_CACHE = 1024
// Emoji, each with what changes it: a flag, a keycap, or pictures joined into one.
const EMOJI = /\p{Regional_Indicator}{2}|[#*\d]\uFE0F?\u20E3|[\p{Extended_Pictographic}\p{Emoji_Modifier}][\uFE0E\uFE0F\p{Emoji_Modifier}]*[\u{E0020}-\u{E007F}]*(?:\u200D\p{Extended_Pictographic}[\uFE0E\uFE0F\p{Emoji_Modifier}]*)*/gu
// Text that can hold emoji, which is measured at its own size (`is_emoji` in crates/office-engine/src/measure.rs).
const EMOJI_SIZED = /[\u20E3\u2300-\u2BFF\uFE0F\uD83C-\uD83E]/
let emojiCtx: OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D | null = null
const colorsCache = new Map<string, boolean>()
const FONT_RE = /^(?:(italic) )?(?:(bold) )?(\d+(?:\.\d+)?)px (.+)$/

function setBounded<K, V>(map: Map<K, V>, key: K, value: V, limit: number) {
  map.delete(key)
  map.set(key, value)
  if (map.size > limit) {
    const oldest = map.keys().next().value
    if (oldest !== undefined) map.delete(oldest)
  }
}

function faceBucket(faceKey: string) {
  let bucket = widthsByFace.get(faceKey)
  if (bucket) {
    widthsByFace.delete(faceKey)
    widthsByFace.set(faceKey, bucket)
    return bucket
  }
  const overhead = 64 + faceKey.length * 2
  bucket = { map: new Map(), bytes: overhead }
  widthsByFace.set(faceKey, bucket)
  totalCachedWidthBytes += overhead
  return bucket
}

function evictWidths(keepFace: string) {
  lastWidthFont = ''
  lastWidthInfo = null
  lastWidthBucket = null
  for (const [faceKey, bucket] of widthsByFace) {
    if (totalCachedWidths <= MAX_WIDTH_CACHE && totalCachedWidthBytes <= MAX_WIDTH_BYTES) break
    if (faceKey === keepFace) continue
    totalCachedWidths -= bucket.map.size
    totalCachedWidthBytes -= bucket.bytes
    widthsByFace.delete(faceKey)
  }
  if (totalCachedWidths > MAX_WIDTH_CACHE || totalCachedWidthBytes > MAX_WIDTH_BYTES) {
    const bucket = widthsByFace.get(keepFace)
    if (bucket) {
      for (const [text] of bucket.map) {
        if (totalCachedWidths <= MAX_WIDTH_CACHE && totalCachedWidthBytes <= MAX_WIDTH_BYTES) break
        bucket.map.delete(text)
        const entryBytes = 64 + text.length * 2
        bucket.bytes -= entryBytes
        totalCachedWidths--
        totalCachedWidthBytes -= entryBytes
      }
    }
  }
}

function fontInfo(font: string) {
  const hit = fontInfoCache.get(font)
  if (hit) {
    fontInfoCache.delete(font)
    fontInfoCache.set(font, hit)
    return hit
  }
  const scaled = FONT_RE.exec(font)
  const faceKey = scaled ? `${scaled[1] ?? ''} ${scaled[2] ?? ''} ${scaled[4]}` : font
  const size = scaled ? Number(scaled[3]) : 0
  const scale = scaled ? size / 100 : 1
  const measureFont = scaled && size !== 100 ? `${scaled[1] ? 'italic ' : ''}${scaled[2] ? 'bold ' : ''}100px ${scaled[4]}` : font
  const info = { faceKey, size, scale, measureFont }
  setBounded(fontInfoCache, font, info, MAX_META_CACHE)
  return info
}

/** How to measure `text`: at 100px, for every size, unless it has emoji. A Mac's are wider for their size in small text. */
function widthInfo(font: string, text: string) {
  return EMOJI_SIZED.test(text) ? { faceKey: font, scale: 1, measureFont: font } : fontInfo(font)
}

/** Whether `emoji` is drawn in colors of its own, which depends on the computer's fonts. */
function hasColors(font: string, emoji: string): boolean {
  const { faceKey, measureFont } = fontInfo(font)
  const key = `${faceKey}\0${emoji}`
  let colors = colorsCache.get(key)
  if (colors === undefined) {
    const size = 24
    if (!emojiCtx) {
      const canvas = typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(size, size) : Object.assign(document.createElement('canvas'), { width: size, height: size })
      emojiCtx = canvas.getContext('2d', { willReadFrequently: true }) as OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D
      emojiCtx.scale(size / 120, size / 120)
      emojiCtx.fillStyle = '#f0f'
    }
    emojiCtx.clearRect(0, 0, 120, 120)
    emojiCtx.font = usableFont(measureFont)
    emojiCtx.fillText(emoji, 0, 100)
    const px = emojiCtx.getImageData(0, 0, size, size).data
    colors = false
    for (let i = 0; i < px.length && !colors; i += 4) colors = px[i + 3] > 128 && (px[i] < 250 || px[i + 1] > 5 || px[i + 2] < 250)
  }
  setBounded(colorsCache, key, colors, MAX_META_CACHE)
  return colors
}

let probe: HTMLSpanElement | null = null

/** A font's normal line height, from a line box: the ascent and descent plus the line gap. */
function normalLineHeight(font: string) {
  if (!probe) {
    probe = document.createElement('span')
    probe.style.cssText = 'position:absolute;visibility:hidden;left:-9999px;top:0;line-height:normal;white-space:pre'
    probe.textContent = 'Hg'
    document.body.appendChild(probe)
  }
  probe.style.font = font
  probe.style.lineHeight = 'normal'
  return probe.getBoundingClientRect().height
}
const requested = new Map<string, true>()
const listeners = new Set<() => void>()
const usableCache = new Map<string, string>()
let notifyTimer = 0
/** Fonts text was measured without, still loading. */
const arriving = new Set<Promise<void>>()
/** How many times fonts have arrived or gone. */
let arrivals = 0

/** Invalid document font names must not throw through a borrowed WASM document. */
function usableFont(font: string) {
  const cached = usableCache.get(font)
  if (cached !== undefined) {
    usableCache.delete(font)
    usableCache.set(font, cached)
    return cached
  }
  let resolved: string
  if (CSS.supports('font', font)) {
    resolved = font
  } else {
    const size = parseFloat(font.replace(/^(italic |bold )*/, ''))
    resolved = `${Number.isFinite(size) && size > 0 ? size : 16}px sans-serif`
  }
  setBounded(usableCache, font, resolved, MAX_META_CACHE)
  return resolved
}

/** Loads the page's fonts that `font` names, and gives those that hadn't loaded yet. */
async function requestFont(font: string): Promise<FontFace[]> {
  try {
    const waiting = new Set([...document.fonts].filter((face) => face.status !== 'loaded'))
    return (await document.fonts.load(font)).filter((face) => waiting.has(face))
  } catch {
    return []
  }
}

/**
 * Whether what `ctx` measures now is what the page draws. Chromium's `check` says so when the
 * computer has a font of the same name, as LibreOffice installs Carlito, though it draws with the
 * page's. If the text needs that one, measuring has started loading it.
 */
function fontReady(font: string) {
  ctx.measureText('x')
  return document.fonts.check(font) && ![...document.fonts].some((face) => face.status === 'loading')
}

function setFont(font: string) {
  if (font === current) return
  const usable = usableFont(font)
  ctx.font = usable
  current = font
  if (!requested.has(usable)) {
    setBounded(requested, usable, true, MAX_META_CACHE)
    if (fontReady(usable)) return
    const arrival = requestFont(usable).then((faces) => {
      arriving.delete(arrival)
      if (faces.length) fontsChanged()
    })
    arriving.add(arrival)
  }
}

/** The engine of the Mac and Linux apps, and of Safari. Without a graphics card it's slow to draw what others do fast. */
export const webKit = typeof navigator !== 'undefined' && /AppleWebKit(?!.*Chrom)/.test(navigator.userAgent)

export const host = {
  /** Whether the page draws a box's own shadow fast (`cast` in crates/office-engine/src/html.rs). WebKit doesn't. */
  boxShadows: !webKit,
  width(font: string, text: string): number {
    // Text advances scale linearly with size, so cache a word once per face rather than once
    // per face and size. Body, headings, footnotes and captions then share the same entries.
    let info: { faceKey: string; scale: number; measureFont: string }
    let bucket: { map: Map<string, number>; bytes: number }
    if (EMOJI_SIZED.test(text)) {
      info = widthInfo(font, text)
      bucket = faceBucket(info.faceKey)
    } else if (font === lastWidthFont && lastWidthInfo && lastWidthBucket) {
      info = lastWidthInfo
      bucket = lastWidthBucket
    } else {
      info = lastWidthInfo = fontInfo(font)
      bucket = faceBucket(info.faceKey)
      lastWidthFont = font
      lastWidthBucket = bucket
    }
    const hit = bucket.map.get(text)
    if (hit !== undefined) return info.scale === 1 ? hit : hit * info.scale
    setFont(info.measureFont)
    // Entries are the width at 100px, whatever size first needed them; each caller scales for its
    // own font size. Those with emoji are at the size asked for.
    const width = ctx.measureText(text).width
    const entryBytes = 64 + text.length * 2
    bucket.map.set(text, width)
    bucket.bytes += entryBytes
    totalCachedWidths++
    totalCachedWidthBytes += entryBytes
    if (totalCachedWidths > MAX_WIDTH_CACHE || totalCachedWidthBytes > MAX_WIDTH_BYTES) {
      evictWidths(info.faceKey)
    }
    return info.scale === 1 ? width : width * info.scale
  },
  metrics(font: string): number[] {
    const hit = metricsCache.get(font)
    if (hit) {
      metricsCache.delete(font)
      metricsCache.set(font, hit)
      return hit
    }
    const info = fontInfo(font)
    setFont(font)
    const m = ctx.measureText('Hg')
    const px = info.size || parseFloat(font.replace(/^(italic |bold )*/, '')) || 16
    const ascent = m.fontBoundingBoxAscent || px * 0.8
    const descent = m.fontBoundingBoxDescent || px * 0.2
    const normalHeight = normalLineHeight(ctx.font)
    const gap = Math.max(0, normalHeight - ascent - descent)
    const v: [number, number, number] = [ascent, descent, gap < 0.05 ? 0 : gap]
    setBounded(metricsCache, font, v, MAX_META_CACHE)
    return v
  },
  /** Today's date or the time, as Office's field `kind` shows it in `lang`. */
  date: (kind: string, lang: string): string | undefined => dateField(kind, lang),
  /** `text` in parts: every second one is emoji that `font` shows in colors of their own. */
  colored(font: string, text: string): string[] {
    const parts: string[] = []
    let at = 0
    for (const { 0: emoji, index } of text.matchAll(EMOJI)) {
      if (!hasColors(font, emoji)) continue
      parts.push(text.slice(at, index), emoji)
      at = index + emoji.length
    }
    parts.push(text.slice(at))
    return parts
  },
}

/** The size to measure a face's height at, where rounding it to whole pixels makes no difference. */
const LARGE = 1000

/**
 * Measurement for Word documents. The page rounds a font's height to whole pixels, which adds up to lines
 * more or less on a page than Word has. So lines are as high as the font says, and the rounded ascent
 * comes last, for placing the text the page draws.
 */
export const wordHost = {
  ...host,
  metrics(font: string): number[] {
    const [ascent, descent, gap] = host.metrics(font)
    const { faceKey, size } = fontInfo(font)
    if (!size) return [ascent, descent, gap, ascent]
    let exact = exactCache.get(faceKey)
    if (!exact) {
      setFont(font.replace(`${size}px`, `${LARGE}px`))
      const m = ctx.measureText('Hg')
      const [up, down] = [m.fontBoundingBoxAscent || LARGE * 0.8, m.fontBoundingBoxDescent || LARGE * 0.2]
      exact = [up / LARGE, down / LARGE, Math.max(0, normalLineHeight(ctx.font) - up - down) / LARGE]
      setBounded(exactCache, faceKey, exact, MAX_META_CACHE)
    }
    return [exact[0] * size, exact[1] * size, exact[2] * size, ascent]
  },
}

/**
 * Measurement for bulk grid printing (PDF export): the Rust engine keeps its own bounded width
 * cache per document, so misses here skip the shared width map rather than evicting the open
 * editor's widths for thousands of one-off cell strings. Hits are still shared, but a miss
 * never creates a bucket: print-only faces would grow it without anyone calling evictWidths.
 */
export const printHost = {
  width(font: string, text: string): number {
    const info = widthInfo(font, text)
    const cached = widthsByFace.get(info.faceKey)?.map.get(text)
    if (cached !== undefined) return info.scale === 1 ? cached : cached * info.scale
    setFont(info.measureFont)
    const width = ctx.measureText(text).width
    return info.scale === 1 ? width : width * info.scale
  },
  metrics: host.metrics,
}

/** A font arrived or went (one finished loading, or a downloaded font was added or removed): measure again. */
export function fontsChanged() {
  arrivals++
  releaseMeasurements()
  window.clearTimeout(notifyTimer)
  notifyTimer = window.setTimeout(notify, 30)
}

function notify() {
  window.clearTimeout(notifyTimer)
  notifyTimer = 0
  listeners.forEach((f) => f())
}

/**
 * Waits for the fonts text was measured without, and has every document measure again. Says whether
 * any arrived, so what was read just before is out of date.
 */
export async function fontsSettled(): Promise<boolean> {
  const before = notifyTimer ? -1 : arrivals
  while (arriving.size) await Promise.all(arriving)
  if (notifyTimer) notify()
  return arrivals !== before
}

/** What `read` gives, measured with the fonts it needs. It reads right away, and again if one arrives. */
export async function withFonts<T>(read: () => T): Promise<T> {
  for (;;) {
    const out = read()
    if (!(await fontsSettled())) return out
  }
}

/** Loads the faces `fonts` (CSS fonts) draw in, to measure with them next. */
export async function loadFonts(fonts: Iterable<string>) {
  for (const font of fonts) setFont(font)
  await fontsSettled()
}

function releaseMeasurements() {
  metricsCache.clear()
  exactCache.clear()
  colorsCache.clear()
  widthsByFace.clear()
  lastWidthFont = ''
  lastWidthInfo = null
  lastWidthBucket = null
  totalCachedWidths = 0
  totalCachedWidthBytes = 0
}

/** Called when a font the engine measured with finishes loading: lay out again. */
export function onFontsChanged(f: () => void) {
  listeners.add(f)
  return () => listeners.delete(f)
}

/** Loads the regular and bold faces of `families` (CSS family lists) before the first layout. */
export async function preloadFonts(families: string[]) {
  const loads: Promise<unknown>[] = []
  for (const family of new Set(families)) {
    // Regular and bold are worth waiting for: most body text uses one of them. Italic faces stay
    // lazy, because preloading them here would swallow the font-change invalidation that actual
    // italic use relies on when the face arrives.
    for (const prefix of ['', 'bold ']) {
      const font = usableFont(`${prefix}16px ${family}`)
      setBounded(requested, font, true, MAX_META_CACHE)
      loads.push(requestFont(font))
    }
  }
  await Promise.all(loads)
  metricsCache.clear()
}
