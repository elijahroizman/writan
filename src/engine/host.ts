// The engine measures text through the app: a canvas with the fonts the page draws in, so the
// lines it breaks are the lines that show. Fonts load on first use; when one arrives the engine
// is told to measure again (onFontsChanged).

import './fonts/fonts.css'

const canvas: OffscreenCanvas | HTMLCanvasElement = typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(1, 1) : document.createElement('canvas')
const ctx = canvas.getContext('2d') as OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D
let current = ''
const metricsCache = new Map<string, [number, number, number]>()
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
let probe: HTMLSpanElement | null = null

/**
 * A font's normal line height, from a line box: the ascent and descent plus the line gap. Browsers
 * round all three to whole pixels at each size, so this is measured per size, not scaled from
 * 100px. The probe sits in a strictly contained empty box, so a new font lays out only that box.
 */
function normalLineHeight(font: string) {
  if (!probe) {
    const box = document.createElement('div')
    box.dataset.fontProbe = ''
    box.style.cssText = 'position:fixed;left:-9999px;top:0;width:0;height:0;overflow:hidden;visibility:hidden;contain:strict;pointer-events:none'
    probe = document.createElement('span')
    probe.style.cssText = 'position:absolute;left:0;top:0;line-height:normal;white-space:pre'
    probe.textContent = 'Hg'
    box.appendChild(probe)
    document.body.appendChild(box)
  }
  probe.style.font = font
  probe.style.lineHeight = 'normal'
  return probe.getBoundingClientRect().height
}
const requested = new Set<string>()
const listeners = new Set<() => void>()
const usableCache = new Map<string, string>()
let notifyTimer = 0

function rememberRequested(font: string) {
  requested.delete(font)
  requested.add(font)
  if (requested.size > MAX_META_CACHE) {
    const oldest = requested.values().next().value
    if (oldest !== undefined) requested.delete(oldest)
  }
}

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

function requestFont(font: string): Promise<FontFace[]> {
  try {
    return document.fonts.check(font) ? Promise.resolve([]) : document.fonts.load(font).catch(() => [])
  } catch {
    return Promise.resolve([])
  }
}

function setFont(font: string) {
  if (font === current) return
  const usable = usableFont(font)
  ctx.font = usable
  current = font
  if (!requested.has(usable)) {
    rememberRequested(usable)
    void requestFont(usable).then((faces) => {
      if (faces.length) fontsChanged()
    })
  }
}

export const host = {
  width(font: string, text: string): number {
    // Text advances scale linearly with size, so cache a word once per face rather than once
    // per face and size. Body, headings, footnotes and captions then share the same entries.
    let info: { faceKey: string; size: number; scale: number; measureFont: string }
    let bucket: { map: Map<string, number>; bytes: number }
    if (font === lastWidthFont && lastWidthInfo && lastWidthBucket) {
      info = lastWidthInfo
      bucket = lastWidthBucket
    } else {
      info = fontInfo(font)
      bucket = faceBucket(info.faceKey)
      lastWidthFont = font
      lastWidthInfo = info
      lastWidthBucket = bucket
    }
    const hit = bucket.map.get(text)
    if (hit !== undefined) return info.scale === 1 ? hit : hit * info.scale
    setFont(info.measureFont)
    // Entries are always the width at 100px, whatever size first needed them; each caller scales
    // for its own font size.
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
}

/**
 * Measurement for bulk grid printing (PDF export): the Rust engine keeps its own bounded width
 * cache per document, so misses here skip the shared width map rather than evicting the open
 * editor's widths for thousands of one-off cell strings. Hits are still shared, but a miss
 * never creates a bucket: print-only faces would grow it without anyone calling evictWidths.
 */
export const printHost = {
  width(font: string, text: string): number {
    const info = fontInfo(font)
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
  releaseMeasurements()
  window.clearTimeout(notifyTimer)
  notifyTimer = window.setTimeout(() => listeners.forEach((f) => f()), 30)
}

function releaseMeasurements() {
  metricsCache.clear()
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
  const loads: Promise<FontFace[]>[] = []
  for (const family of new Set(families)) {
    // Regular and bold are worth waiting for: most body text uses one of them. Italic faces stay
    // lazy, because preloading them here would swallow the font-change invalidation that actual
    // italic use relies on when the face arrives.
    for (const prefix of ['', 'bold ']) {
      const font = usableFont(`${prefix}16px ${family}`)
      rememberRequested(font)
      loads.push(requestFont(font))
    }
  }
  const faces = (await Promise.all(loads)).flat()
  if (faces.length) forgetMetrics(faces)
}

const unquote = (name: string) => name.trim().replace(/^(["'])(.*)\1$/, '$2')
const isBold = (face: FontFace) => face.weight === 'bold' || parseInt(face.weight) >= 600
const isItalic = (face: FontFace) => face.style !== 'normal'

/**
 * Forgets the metrics of the fonts that `faces`, which just loaded, draw: those may be the
 * fallback's. Other fonts keep theirs, so opening a document doesn't measure the open ones' fonts
 * again. WebKit unloads faces no page draws with, and loads them again here.
 */
function forgetMetrics(faces: FontFace[]) {
  const families = new Set(faces.map((face) => unquote(face.family)))
  for (const font of metricsCache.keys()) {
    const m = FONT_RE.exec(font)
    if (!m) {
      metricsCache.delete(font)
      continue
    }
    const named = m[4].split(',').map(unquote).filter((name) => families.has(name))
    if (!named.length) continue
    const bold = !!m[2]
    const italic = !!m[1]
    const fits = (face: FontFace) => isBold(face) === bold && isItalic(face) === italic
    const drawn = named.some((name) => {
      if (faces.some((face) => unquote(face.family) === name && fits(face))) return true
      // No face of its own: the browser makes this style from another face of the family.
      return ![...document.fonts].some((face) => unquote(face.family) === name && fits(face))
    })
    if (drawn) metricsCache.delete(font)
  }
}
