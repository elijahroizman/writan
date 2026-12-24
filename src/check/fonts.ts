// Which fonts a document names that this computer doesn't have. Writan draws those in a font it
// ships, so lines can break differently from a computer that has the real one. Office's own
// fonts aren't counted: Writan ships fonts with their exact widths (crates/office-engine
// style.rs `SUBSTITUTES`), so the layout is the same either way.

/** Fonts whose widths Writan's shipped fonts match exactly, lowercase. */
const SAME_WIDTHS = new Set([
  'calibri',
  'calibri light',
  'cambria',
  'cambria math',
  'arial',
  'helvetica',
  'helvetica neue',
  'arial nova',
  'arial narrow',
  'liberation sans narrow',
  'times new roman',
  'times',
  'courier new',
  'courier',
])

/** The fonts Writan ships, which every computer running it has. */
const SHIPPED = new Set(['carlito', 'caladea', 'liberation sans', 'liberation serif', 'liberation mono', 'writan sans narrow', 'noto sans', 'inter'])

const GENERIC = new Set(['serif', 'sans-serif', 'monospace', 'cursive', 'fantasy', 'system-ui'])

/** The first family in a CSS font or family list: `bold 24px "Gill Sans", "Carlito", sans-serif` gives `Gill Sans`. */
export function firstFamily(font: string): string | null {
  const list = font.replace(/^(?:(?:italic|oblique|bold|normal|small-caps|\d{3})\s+)*(?:[\d.]+px\s+)?/, '')
  const first = list.split(',')[0]?.trim().replace(/^["']|["']$/g, '')
  if (!first || GENERIC.has(first.toLowerCase())) return null
  return first
}

/** The size in a CSS font, in pixels. */
export function fontPx(font: string): number | null {
  const m = /(?:^|\s)([\d.]+)px\s/.exec(font)
  return m ? Number(m[1]) : null
}

let probe: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null = null
const installed = new Map<string, boolean>()
const SAMPLE = 'mmmmmmmmmmlliWW@#0123456789 Quick fox'

/** Whether the computer has `family`: text in it measures differently from each generic font. */
export function hasFont(family: string): boolean {
  const key = family.toLowerCase()
  if (SHIPPED.has(key)) return true
  const known = installed.get(key)
  if (known !== undefined) return known
  probe ??= (typeof OffscreenCanvas !== 'undefined' ? new OffscreenCanvas(1, 1) : document.createElement('canvas')).getContext('2d') as CanvasRenderingContext2D
  if (!probe) return true
  const quoted = `"${family.replace(/"/g, '')}"`
  let found = false
  for (const generic of ['monospace', 'serif', 'sans-serif']) {
    probe.font = `72px ${generic}`
    const base = probe.measureText(SAMPLE).width
    probe.font = `72px ${quoted}, ${generic}`
    if (Math.abs(probe.measureText(SAMPLE).width - base) > 0.5) {
      found = true
      break
    }
  }
  installed.set(key, found)
  return found
}

/** A font the layout could differ in: one this computer lacks, with no shipped font of the same widths. */
export function missingFont(family: string): boolean {
  const key = family.toLowerCase()
  return !SAME_WIDTHS.has(key) && !hasFont(family)
}

/** An Office font of the same kind as `family`, to use instead of it. */
export function replacementFont(family: string): string {
  const f = family.toLowerCase()
  if (/mono|courier|consolas|menlo|code|typewriter/.test(f)) return 'Courier New'
  if (/serif/.test(f) && !/sans/.test(f)) return 'Times New Roman'
  if (/times|georgia|garamond|cambria|book|palatino|baskerville|minion|caladea/.test(f)) return 'Times New Roman'
  return 'Arial'
}
