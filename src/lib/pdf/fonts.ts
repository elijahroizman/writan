import caladeaBoldItalicUrl from '../../engine/fonts/Caladea-BoldItalic.woff2?url'
import caladeaBoldUrl from '../../engine/fonts/Caladea-Bold.woff2?url'
import caladeaItalicUrl from '../../engine/fonts/Caladea-Italic.woff2?url'
import caladeaRegularUrl from '../../engine/fonts/Caladea-Regular.woff2?url'
import carlitoBoldItalicUrl from '../../engine/fonts/Carlito-BoldItalic.woff2?url'
import carlitoBoldUrl from '../../engine/fonts/Carlito-Bold.woff2?url'
import carlitoItalicUrl from '../../engine/fonts/Carlito-Italic.woff2?url'
import carlitoRegularUrl from '../../engine/fonts/Carlito-Regular.woff2?url'
import liberationMonoBoldItalicUrl from '../../engine/fonts/LiberationMono-BoldItalic.woff2?url'
import liberationMonoBoldUrl from '../../engine/fonts/LiberationMono-Bold.woff2?url'
import liberationMonoItalicUrl from '../../engine/fonts/LiberationMono-Italic.woff2?url'
import liberationMonoRegularUrl from '../../engine/fonts/LiberationMono-Regular.woff2?url'
import liberationSansBoldItalicUrl from '../../engine/fonts/LiberationSans-BoldItalic.woff2?url'
import liberationSansBoldUrl from '../../engine/fonts/LiberationSans-Bold.woff2?url'
import liberationSansItalicUrl from '../../engine/fonts/LiberationSans-Italic.woff2?url'
import liberationSansRegularUrl from '../../engine/fonts/LiberationSans-Regular.woff2?url'
import liberationSerifBoldItalicUrl from '../../engine/fonts/LiberationSerif-BoldItalic.woff2?url'
import liberationSerifBoldUrl from '../../engine/fonts/LiberationSerif-Bold.woff2?url'
import liberationSerifItalicUrl from '../../engine/fonts/LiberationSerif-Italic.woff2?url'
import liberationSerifRegularUrl from '../../engine/fonts/LiberationSerif-Regular.woff2?url'
import notoArabicBoldUrl from '../../engine/fonts/pdf/NotoSansArabic-Bold.woff2?url'
import notoArabicRegularUrl from '../../engine/fonts/pdf/NotoSansArabic-Regular.woff2?url'
import notoMathRegularUrl from '../../engine/fonts/pdf/NotoSansMath-Regular.woff2?url'
import notoSansRegularUrl from '../../engine/fonts/pdf/NotoSans-Regular.woff2?url'
import writanSansNarrowBoldItalicUrl from '../../engine/fonts/WritanSansNarrow-BoldItalic.woff2?url'
import writanSansNarrowBoldUrl from '../../engine/fonts/WritanSansNarrow-Bold.woff2?url'
import writanSansNarrowItalicUrl from '../../engine/fonts/WritanSansNarrow-Italic.woff2?url'
import writanSansNarrowRegularUrl from '../../engine/fonts/WritanSansNarrow-Regular.woff2?url'
import { isTauri } from '../platform'
import { packBlobs } from './blobs'

const FONT_URLS: Record<string, string> = {
  'carlito:regular': carlitoRegularUrl,
  'carlito:bold': carlitoBoldUrl,
  'carlito:italic': carlitoItalicUrl,
  'carlito:bold-italic': carlitoBoldItalicUrl,
  'caladea:regular': caladeaRegularUrl,
  'caladea:bold': caladeaBoldUrl,
  'caladea:italic': caladeaItalicUrl,
  'caladea:bold-italic': caladeaBoldItalicUrl,
  'liberation-sans:regular': liberationSansRegularUrl,
  'liberation-sans:bold': liberationSansBoldUrl,
  'liberation-sans:italic': liberationSansItalicUrl,
  'liberation-sans:bold-italic': liberationSansBoldItalicUrl,
  'liberation-serif:regular': liberationSerifRegularUrl,
  'liberation-serif:bold': liberationSerifBoldUrl,
  'liberation-serif:italic': liberationSerifItalicUrl,
  'liberation-serif:bold-italic': liberationSerifBoldItalicUrl,
  'liberation-mono:regular': liberationMonoRegularUrl,
  'liberation-mono:bold': liberationMonoBoldUrl,
  'liberation-mono:italic': liberationMonoItalicUrl,
  'liberation-mono:bold-italic': liberationMonoBoldItalicUrl,
  'writan-sans-narrow:regular': writanSansNarrowRegularUrl,
  'writan-sans-narrow:bold': writanSansNarrowBoldUrl,
  'writan-sans-narrow:italic': writanSansNarrowItalicUrl,
  'writan-sans-narrow:bold-italic': writanSansNarrowBoldItalicUrl,
  'noto-arabic:regular': notoArabicRegularUrl,
  'noto-arabic:bold': notoArabicBoldUrl,
  'noto-math:regular': notoMathRegularUrl,
  'noto-sans:regular': notoSansRegularUrl,
}

const fontCache = new Map<string, Promise<Uint8Array>>()

async function fetchFont(key: string): Promise<Uint8Array> {
  const cached = fontCache.get(key)
  if (cached) return cached
  const url = FONT_URLS[key]
  if (!url) throw new Error(`Missing bundled PDF font: ${key}`)
  const pending = fetch(url)
    .then((res) => {
      if (!res.ok) throw new Error(`Failed to fetch PDF font ${key}: ${res.status}`)
      return res.arrayBuffer()
    })
    .then((buf) => new Uint8Array(buf))
    .catch((err) => {
      fontCache.delete(key)
      throw err
    })
  fontCache.set(key, pending)
  return pending
}

function familyBucket(raw: string): string | null {
  const name = raw.trim().replace(/^['"]|['"]$/g, '').toLowerCase()
  switch (name) {
    case 'calibri':
    case 'aptos':
    case 'carlito':
      return 'carlito'
    case 'cambria':
    case 'caladea':
      return 'caladea'
    case 'arial':
    case 'helvetica':
    case 'segoe ui':
    case 'liberation sans':
    case 'sans-serif':
    case 'system-ui':
      return 'liberation-sans'
    case 'arial narrow':
    case 'liberation sans narrow':
    case 'writan sans narrow':
      return 'writan-sans-narrow'
    case 'times new roman':
    case 'times':
    case 'georgia':
    case 'liberation serif':
    case 'serif':
      return 'liberation-serif'
    case 'courier new':
    case 'courier':
    case 'liberation mono':
    case 'monospace':
      return 'liberation-mono'
    case 'noto sans arabic':
      return 'noto-arabic'
    case 'cambria math':
    case 'noto sans math':
      return 'noto-math'
    case 'noto sans':
      return 'noto-sans'
    default:
      return null
  }
}

/** The bundled fonts' names on the page (src/engine/fonts/fonts.css). */
const PAGE_NAMES: Record<string, string> = {
  carlito: 'Carlito',
  caladea: 'Caladea',
  'liberation-sans': 'Liberation Sans',
  'liberation-serif': 'Liberation Serif',
  'liberation-mono': 'Liberation Mono',
  'writan-sans-narrow': 'Writan Sans Narrow',
}

/** A style's font as the PDF draws it: itself where it's installed, or the bundled one that stands in for it. */
export async function pdfFont(css: string): Promise<string> {
  const { buckets, families, bold, italic } = parseStyleFonts(css)
  if (isTauri) {
    const variant = bold && italic ? 'bold-italic' : bold ? 'bold' : italic ? 'italic' : 'regular'
    for (const name of systemFamilies(families)) if (await systemFont(name, variant)) return css
  }
  const name = PAGE_NAMES[buckets[0]]
  const size = /\d+(?:\.\d+)?(?:px|pt)/.exec(css)?.[0]
  return name && size ? `${italic ? 'italic ' : ''}${bold ? 'bold ' : ''}${size} "${name}"` : css
}

function parseStyleFonts(css: string): { buckets: string[]; families: string; bold: boolean; italic: boolean } {
  let bold = false
  let italic = false
  let tail = css.trimStart()
  while (tail.length) {
    const end = tail.search(/[\s/]/)
    const token = end === -1 ? tail : tail.slice(0, end)
    tail = end === -1 ? '' : tail.slice(end).trimStart()
    if (/^\d+(?:\.\d+)?(?:px|pt)$/.test(token)) {
      if (tail.startsWith('/')) {
        tail = tail.slice(1).trimStart()
        const ws = tail.search(/\s/)
        tail = ws === -1 ? '' : tail.slice(ws).trimStart()
      }
      break
    }
    if (token === 'bold' || token === 'bolder' || (/^\d+$/.test(token) && Number(token) >= 600)) bold = true
    if (token === 'italic' || token === 'oblique') italic = true
    if (!token) break
  }
  const buckets: string[] = []
  for (const part of tail.split(',')) {
    const b = familyBucket(part)
    if (b && !buckets.includes(b)) buckets.push(b)
  }
  return { buckets, families: tail, bold, italic }
}

const ARABIC_RE = /[\u0600-\u06FF\u0750-\u077F\u08A0-\u08FF\uFB50-\uFDFF\uFE70-\uFEFF]/
const HEBREW_RE = /[\u0590-\u05FF]/
const MATH_RE = /[\u0370-\u03FF\u1D00-\u1DBF\u2070-\u23FF\u25A0-\u27FF\u2900-\u2BFF]/
const EXTENDED_NON_LATIN_RE = /[^\u0000-\u024F]/

function addVariant(needed: Set<string>, bucket: string, bold: boolean, italic: boolean) {
  const variant = bold && italic ? 'bold-italic' : bold ? 'bold' : italic ? 'italic' : 'regular'
  const key = `${bucket}:${variant}`
  if (FONT_URLS[key]) needed.add(key)
  else if (bold && FONT_URLS[`${bucket}:bold`]) needed.add(`${bucket}:bold`)
  else if (FONT_URLS[`${bucket}:regular`]) needed.add(`${bucket}:regular`)
}

/** The font pack key prefix of an installed font (office-pdf's fonts.rs). */
const SYSTEM_PREFIX = 'system/'

/**
 * Names the page always has, its bundled fonts (src/engine/fonts/fonts.css) and generic families,
 * so a family after one in a CSS list never draws. The Noto fonts are bundled for PDFs only.
 */
const BUNDLED_NAMES = new Set(['carlito', 'caladea', 'liberation sans', 'liberation serif', 'liberation mono', 'writan sans narrow', 'sans-serif', 'serif', 'monospace', 'system-ui'])

/** A CSS family name in ASCII lower case, as office-pdf's fonts.rs keys it. */
function keyName(name: string): string {
  return name.replace(/[A-Z]/g, (c) => c.toLowerCase())
}

/** The family names in a CSS list, unquoted. A comma inside quotes is part of a name. */
function familyList(css: string): string[] {
  const names: string[] = []
  let quote = ''
  let start = 0
  for (let i = 0; i <= css.length; i++) {
    const ch = css[i]
    if (quote) {
      if (ch === quote) quote = ''
    } else if (ch === '"' || ch === "'") {
      quote = ch
    } else if (ch === ',' || ch === undefined) {
      const name = css.slice(start, i).replace(/^[ '"]+|[ '"]+$/g, '')
      if (name) names.push(name)
      start = i + 1
    }
  }
  return names
}

/**
 * The families in a CSS list the computer may have, before the first bundled one: the page draws
 * in the first of these that's installed, so the PDF embeds that one (office-pdf's fonts.rs tries
 * `system/<name>` keys before the bundled font that stands in for them).
 */
function systemFamilies(css: string): string[] {
  const names: string[] = []
  for (const name of familyList(css)) {
    if (BUNDLED_NAMES.has(keyName(name))) break
    names.push(name)
  }
  return names
}

/**
 * Installed fonts fetched before, least recently used first. Fetching one from the app takes 15
 * to 20 ms on Windows, more than a warm export of a normal document, so a session's fonts stay
 * up to this many bytes.
 */
const SYSTEM_FONT_BYTES = 32 * 1024 * 1024
const SYSTEM_FONT_ENTRIES = 128
const MISS_TTL_MS = 60_000
interface CachedFont {
  pending: Promise<Uint8Array | null>
  size: number
  expires: number
}
const systemFontCache = new Map<string, CachedFont>()
let systemFontTotal = 0

function trimSystemFonts() {
  for (const [key, entry] of systemFontCache) {
    if (systemFontCache.size <= SYSTEM_FONT_ENTRIES && systemFontTotal <= SYSTEM_FONT_BYTES) break
    systemFontCache.delete(key)
    systemFontTotal -= entry.size
  }
}

/** The installed face of `family` closest to the variant, from the app (src-tauri/src/system_fonts.rs). */
function systemFont(family: string, variant: string, cff = false): Promise<Uint8Array | null> {
  const key = `${family.toLowerCase()}:${variant}${cff ? ':cff' : ''}`
  const cached = systemFontCache.get(key)
  if (cached) {
    systemFontCache.delete(key)
    if (cached.expires > Date.now()) {
      systemFontCache.set(key, cached)
      return cached.pending
    }
    systemFontTotal -= cached.size
  }
  const pending = (async () => {
    const { invoke } = await import('@tauri-apps/api/core')
    const bytes = await invoke<ArrayBuffer>('system_font', { family, bold: variant.startsWith('bold'), italic: variant.endsWith('italic'), ...(cff ? { cff } : {}) })
    return bytes.byteLength ? new Uint8Array(bytes) : null
  })().catch(() => {
    // Retry a failed command on the next export. Only an empty reply means a missing face.
    if (systemFontCache.get(key) === entry) systemFontCache.delete(key)
    return null
  })
  const entry: CachedFont = { pending, size: 0, expires: Infinity }
  systemFontCache.set(key, entry)
  trimSystemFonts()
  void pending.then((bytes) => {
    if (systemFontCache.get(key) !== entry) return
    if (!bytes) {
      entry.expires = Date.now() + MISS_TTL_MS
      return
    }
    // A font bigger than half the budget would push most others out.
    if (bytes.byteLength > SYSTEM_FONT_BYTES / 2) {
      systemFontCache.delete(key)
      return
    }
    entry.size = bytes.byteLength
    systemFontTotal += entry.size
    trimSystemFonts()
  })
  return pending
}

/** Installed fonts one export embeds at most, in bytes. The rest are drawn in the bundled fonts. */
const SYSTEM_FONTS_PER_EXPORT = 64 * 1024 * 1024

/** `system` maps each `system/<lower-case name>:<variant>` key to the family name as written. */
export async function packFonts(keys: Iterable<string>, system: ReadonlyMap<string, string> = new Map(), cff = false): Promise<Uint8Array> {
  const unique = [...new Set(keys)].filter((k) => k in FONT_URLS).sort()
  const bundled = Promise.all(unique.map(async (k): Promise<[string, Uint8Array]> => [k, await fetchFont(k)]))
  const installed = Promise.all(
    [...system].sort(([a], [b]) => (a < b ? -1 : 1)).map(async ([key, family]): Promise<[string, Uint8Array] | null> => {
      const bytes = await systemFont(family, key.slice(key.lastIndexOf(':') + 1), cff)
      return bytes ? [key, bytes] : null
    }),
  )
  const entries = await bundled
  let total = 0
  for (const entry of await installed) {
    if (!entry || total + entry[1].byteLength > SYSTEM_FONTS_PER_EXPORT) continue
    total += entry[1].byteLength
    entries.push(entry)
  }
  return packBlobs(entries)
}

export async function loadFontsForDocument(styles: ReadonlyArray<{ font: string }>, texts: Iterable<string>, hasSvg = false): Promise<Uint8Array> {
  const needed = new Set<string>(['liberation-sans:regular'])
  // The document's own fonts, when the app can read the computer's: the page draws with them.
  const system = new Map<string, string>()
  let anyBold = false
  let anyItalic = false
  for (const s of styles) {
    const parsed = parseStyleFonts(s.font)
    anyBold ||= parsed.bold
    anyItalic ||= parsed.italic
    for (const bucket of parsed.buckets) addVariant(needed, bucket, parsed.bold, parsed.italic)
    if (isTauri) {
      const variant = parsed.bold && parsed.italic ? 'bold-italic' : parsed.bold ? 'bold' : parsed.italic ? 'italic' : 'regular'
      for (const name of systemFamilies(parsed.families)) system.set(`${SYSTEM_PREFIX}${keyName(name)}:${variant}`, name)
    }
  }
  if (hasSvg) {
    addVariant(needed, 'liberation-sans', false, false)
    addVariant(needed, 'liberation-serif', false, false)
  }
  for (const text of texts) {
    if (ARABIC_RE.test(text)) {
      needed.add('noto-arabic:regular')
      if (anyBold) needed.add('noto-arabic:bold')
    }
    if (HEBREW_RE.test(text)) {
      addVariant(needed, 'liberation-sans', anyBold, anyItalic)
      needed.add('noto-sans:regular')
    }
    if (MATH_RE.test(text)) {
      needed.add('noto-math:regular')
      needed.add('noto-sans:regular')
    } else if (EXTENDED_NON_LATIN_RE.test(text)) {
      needed.add('noto-sans:regular')
    }
  }
  return packFonts(needed, system)
}

export async function loadFontsForOcrLayers(layers: ReadonlyArray<{ words: ReadonlyArray<{ text: string }> }>): Promise<Uint8Array> {
  const needed = new Set<string>(['liberation-sans:regular'])
  for (const layer of layers) {
    for (const word of layer.words) {
      if (ARABIC_RE.test(word.text)) needed.add('noto-arabic:regular')
      if (HEBREW_RE.test(word.text) || EXTENDED_NON_LATIN_RE.test(word.text)) needed.add('noto-sans:regular')
      if (MATH_RE.test(word.text)) needed.add('noto-math:regular')
    }
  }
  return packFonts(needed)
}

export type FontVariantName = 'regular' | 'bold' | 'italic' | 'bold-italic'

/** The computer's regular face of `family`, or null. As for typed text, it can have CFF outlines. */
export const installedFont = (family: string): Promise<Uint8Array | null> => systemFont(family, 'regular', true)

/** Whether the computer has `family`, in this variant or at least the regular one. */
export async function hasInstalledFont(family: string, variant: FontVariantName): Promise<boolean> {
  return !!((await systemFont(family, variant, true)) ?? (variant === 'regular' ? null : await systemFont(family, 'regular', true)))
}

/**
 * The fonts for a form field's or text box's text: the bundled one for `family`, the bundled ones
 * for its letters, and `installed` families from the computer.
 */
export async function loadFontsForText(text: string, family: string, variant: FontVariantName, installed: string[]): Promise<Uint8Array> {
  const bold = variant.startsWith('bold')
  const needed = new Set<string>()
  addVariant(needed, familyBucket(family) ?? 'liberation-sans', bold, variant.endsWith('italic'))
  if (ARABIC_RE.test(text)) addVariant(needed, 'noto-arabic', bold, false)
  if (MATH_RE.test(text)) needed.add('noto-math:regular')
  if (EXTENDED_NON_LATIN_RE.test(text)) needed.add('noto-sans:regular')
  const system = new Map<string, string>()
  for (const name of installed) for (const v of new Set([variant, 'regular'])) system.set(`${SYSTEM_PREFIX}${keyName(name)}:${v}`, name)
  return packFonts(needed, system, true)
}
