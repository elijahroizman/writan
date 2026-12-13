// Draws a Markdown preview's equations (the placeholders src/editors/markdown/math.ts renders)
// with the math module, the same layout and font as Word's equations, in the text's colour.

import { loadMath, mathModule, texSvg } from './mathEngine'

const SELECTOR = '[data-tex]:not([data-drawn])'
const MAX_CACHED_SVGS = 256

type CachedResult = { svg: string } | { error: string }

/** Bounded LRU cache of rendered Markdown equations, keyed by display mode, size and source. */
const svgCache = new Map<string, CachedResult>()

function getCached(key: string): CachedResult | undefined {
  const hit = svgCache.get(key)
  if (hit !== undefined) {
    svgCache.delete(key)
    svgCache.set(key, hit)
  }
  return hit
}

function setCached(key: string, value: CachedResult) {
  if (svgCache.size >= MAX_CACHED_SVGS) {
    const oldest = svgCache.keys().next().value
    if (oldest !== undefined) svgCache.delete(oldest)
  }
  svgCache.set(key, value)
}

let openViews = 0

/** Held by each open Markdown editor; clears cached SVGs and WASM glyph paths when the last closes. */
export function retainMarkdownMath(): () => void {
  openViews++
  let released = false
  return () => {
    if (released) return
    released = true
    if (--openViews === 0) clearMarkdownMathCache()
  }
}

/** Releases cached Markdown equation SVGs and WASM glyph paths when no Markdown view stays open. */
export function clearMarkdownMathCache() {
  svgCache.clear()
  mathModule()?.clearMathCache()
}

/**
 * Draws the equations in or among `roots` that aren't drawn yet. Loads the math module the first
 * time a note has one. Resolves to whether anything was drawn, so the caller can measure again.
 */
export async function drawMath(roots: readonly Element[]): Promise<boolean> {
  const found: HTMLElement[] = []
  for (const root of roots) {
    if (root.matches(SELECTOR)) found.push(root as HTMLElement)
    found.push(...root.querySelectorAll<HTMLElement>(SELECTOR))
  }
  if (!found.length) return false
  const m = await loadMath()

  // Pass 1: read computed font sizes before mutating the DOM so style recalculation runs once
  // instead of forcing a synchronous layout on every equation.
  const jobs: { el: HTMLElement; tex: string; display: boolean; size: number }[] = []
  for (const el of found) {
    const tex = el.dataset.tex
    if (el.dataset.drawn !== undefined || tex === undefined) continue
    el.dataset.drawn = ''
    const display = el.classList.contains('math-display')
    const rawSize = parseFloat(getComputedStyle(el).fontSize) || 16
    const size = Math.round(rawSize * 100) / 100
    jobs.push({ el, tex, display, size })
  }
  if (!jobs.length) return false

  // Pass 2: render (hitting the bounded cache for repeated formulas) and write DOM in one batch.
  for (const { el, tex, display, size } of jobs) {
    const key = `${display ? '1' : '0'}:${size}:${tex}`
    let out = getCached(key)
    if (!out) {
      const rendered = texSvg(m, tex, display, size, 'currentColor', true)
      out = 'error' in rendered ? { error: rendered.error } : { svg: rendered.svg }
      setCached(key, out)
    }
    if ('error' in out) {
      // Left as its source, marked, with the reason on hover.
      el.classList.add('math-error')
      el.title = out.error
      continue
    }
    el.innerHTML = out.svg
    el.setAttribute('role', 'img')
    el.setAttribute('aria-label', tex)
  }
  return true
}
