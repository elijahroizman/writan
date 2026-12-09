// Draws part of the page into a canvas with html2canvas: a document for a rendering report
// (lib/renderReport.ts), and the whole window for an agent's view_app.

import html2canvas from 'html2canvas'

// Chromium resolves color-mix() to color(srgb …). html2canvas' CSS parser predates that
// notation and rejects the whole capture, so those computed colors are rewritten to rgba()
// in the clone. Only color(srgb) is needed for Writan's color-mix() use; ordinary hex/rgb
// values already pass through unchanged.
function colorChannel(value: string): number {
  if (value === 'none') return 0
  const n = parseFloat(value)
  return Math.max(0, Math.min(255, Math.round(value.endsWith('%') ? n * 2.55 : n * 255)))
}

function alphaChannel(value: string | undefined): number {
  if (!value || value === 'none') return 1
  const n = parseFloat(value)
  return Math.max(0, Math.min(1, value.endsWith('%') ? n / 100 : n))
}

function rgbColor(_match: string, r: string, g: string, b: string, a?: string): string {
  const alpha = Math.round(alphaChannel(a) * 1000) / 1000
  const channels = `${colorChannel(r)}, ${colorChannel(g)}, ${colorChannel(b)}`
  return alpha >= 1 ? `rgb(${channels})` : `rgba(${channels}, ${alpha})`
}

export function rgbaColors(value: string): string {
  return value.replace(/color\(srgb\s+([^\s)]+)\s+([^\s)]+)\s+([^\s)]+)(?:\s*\/\s*([^\s)]+))?\)/gi, rgbColor)
}

const COLOR_PROPS = [
  'color',
  'background-color',
  'border-top-color',
  'border-right-color',
  'border-bottom-color',
  'border-left-color',
  'outline-color',
  'text-decoration-color',
  '-webkit-text-stroke-color',
  'column-rule-color',
  'caret-color',
  'box-shadow',
  'text-shadow',
  'fill',
  'stroke',
]

const CLONE_COLOR_ATTR_PREFIX = 'data-render-report-color-fix'

interface CloneColorFix {
  element: HTMLElement
  index: number
  styles: [string, string][]
}

interface CloneColorMarks {
  token: string
  fixes: CloneColorFix[]
}

let cloneColorMarkRun = 0

/**
 * Marks original elements whose computed color(srgb) values need rgba() inline styles in
 * html2canvas' clone. Positions in the clone are unreliable: html2canvas may insert nodes of
 * its own while cloning spellcheck or other overlay content, so the clone lookup uses these
 * attributes rather than child indexes. Each capture gets its own attribute name so overlapping
 * captures cannot overwrite or clear one another's marks. `clearCloneColorMarks` removes them
 * again, including copies made when a live overlay re-renders itself while capture is in flight.
 */
function markCloneColorFixes(target: HTMLElement): CloneColorMarks {
  const elements = [target, ...target.querySelectorAll<HTMLElement>('*')]
  const fixes: CloneColorFix[] = []
  const token = `r${++cloneColorMarkRun}`
  const attr = `${CLONE_COLOR_ATTR_PREFIX}-${token}`
  for (const el of elements) {
    const computed = getComputedStyle(el)
    const styles: [string, string][] = []
    for (const prop of COLOR_PROPS) {
      const value = computed.getPropertyValue(prop)
      if (!value.includes('color(')) continue
      const fixed = rgbaColors(value)
      if (fixed !== value) styles.push([prop, fixed])
    }
    if (!styles.length) continue
    const fix = { element: el, index: fixes.length, styles }
    el.setAttribute(attr, String(fix.index))
    fixes.push(fix)
  }
  return { token, fixes }
}

function clearCloneColorMarks(marks: CloneColorMarks) {
  const attr = `${CLONE_COLOR_ATTR_PREFIX}-${marks.token}`
  for (const fix of marks.fixes) fix.element.removeAttribute(attr)
  for (const el of document.querySelectorAll(`[${attr}]`)) el.removeAttribute(attr)
}

function applyCloneColorFixes(target: HTMLElement | null, marks: CloneColorMarks) {
  if (!marks.fixes.length || !target) return
  for (const fix of marks.fixes) {
    const selector = `[${CLONE_COLOR_ATTR_PREFIX}-${marks.token}="${fix.index}"]`
    const el = target.matches(selector) ? target : target.querySelector<HTMLElement>(selector)
    if (!el) continue
    for (const [prop, value] of fix.styles) el.style.setProperty(prop, value)
  }
}

export interface CaptureOptions {
  scale: number
  /** The target in html2canvas' copy of the page. */
  locate(clone: Document): HTMLElement | null
  ignoreElements?: (el: Element) => boolean
}

/** Draws `target` into a canvas. */
export async function captureElement(target: HTMLElement, options: CaptureOptions): Promise<HTMLCanvasElement> {
  const colorMarks = markCloneColorFixes(target)
  try {
    return await html2canvas(target, {
      scale: options.scale,
      backgroundColor: rgbaColors(getComputedStyle(target).backgroundColor || getComputedStyle(document.body).backgroundColor),
      logging: false,
      useCORS: true,
      ignoreElements: options.ignoreElements,
      onclone: (documentClone) => applyCloneColorFixes(options.locate(documentClone), colorMarks),
    })
  } finally {
    clearCloneColorMarks(colorMarks)
  }
}

export async function canvasPng(canvas: HTMLCanvasElement): Promise<Uint8Array> {
  const blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/png'))
  if (!blob) throw new Error('The screenshot could not be made.')
  return new Uint8Array(await blob.arrayBuffer())
}
