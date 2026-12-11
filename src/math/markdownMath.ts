// Draws a Markdown preview's equations (the placeholders src/editors/markdown/math.ts renders)
// with the math module, the same layout and font as Word's equations, in the text's colour.

import { loadMath, texSvg } from './mathEngine'

const SELECTOR = '[data-tex]:not([data-drawn])'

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
  for (const el of found) {
    const tex = el.dataset.tex
    if (el.dataset.drawn !== undefined || tex === undefined) continue
    el.dataset.drawn = ''
    const display = el.classList.contains('math-display')
    const size = parseFloat(getComputedStyle(el).fontSize) || 16
    const out = texSvg(m, tex, display, size, 'currentColor')
    if ('error' in out) {
      // Left as its source, marked, with the reason on hover.
      el.classList.add('math-error')
      el.title = out.error
      continue
    }
    el.innerHTML = out.svg
    const svg = el.firstElementChild as SVGSVGElement
    // Line the SVG's baseline up with the text's.
    svg.style.verticalAlign = `${-out.depth}px`
    el.setAttribute('role', 'img')
    el.setAttribute('aria-label', tex)
  }
  return true
}
