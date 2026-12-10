import { mathModule, texSvg } from './mathEngine'
import { encodeLatexTag, LATEX_MATH_PREFIX, normalizeHexColor, parseLatexTag } from './latexTag'
import type { LatexMathSpec, RenderedLatexSvg } from './latexTag'

export { encodeLatexTag, LATEX_MATH_PREFIX, normalizeHexColor, parseLatexTag, type LatexMathSpec, type RenderedLatexSvg }

const fontSizeOf = (spec: LatexMathSpec) => Math.max(6, Math.min(144, Number.isFinite(spec.fontSizePt) ? spec.fontSizePt : 12))

/**
 * Draws LaTeX as a self-contained SVG with its size in pixels, for the equation editor's preview.
 * Needs the math module (loadMath); returns `error` if it isn't loaded or the LaTeX can't be read.
 */
export function renderLatexToSvg(spec: LatexMathSpec): RenderedLatexSvg {
  const source = spec.latex.trim()
  if (!source) return { svg: '', width: 0, height: 0, error: 'Enter a LaTeX expression.' }
  const m = mathModule()
  if (!m) return { svg: '', width: 0, height: 0, error: 'Loading…' }
  const out = texSvg(m, source, spec.display, fontSizeOf(spec) * (96 / 72), normalizeHexColor(spec.color))
  if ('error' in out) return { svg: '', width: 0, height: 0, error: out.error }
  const svg = out.svg.replace('<svg', '<svg style="display:block"')
  return { svg, width: Math.ceil(out.width), height: Math.ceil(out.height) }
}

/**
 * LaTeX as native Office Math (OMML) for Word (`<m:oMath>`, or `<m:oMathPara>` on its own line)
 * or a slide (`<m:oMathPara>` with DrawingML run properties), with its text and the fingerprint
 * the LaTeX tag records. Needs the math module.
 */
export function latexToOmml(spec: LatexMathSpec, target: 'word' | 'slides'): { omml: string; linear: string; fingerprint: string } {
  const m = mathModule()
  if (!m) throw new Error('The equation editor is still loading.')
  const out = JSON.parse(m.texToOmml(spec.latex.trim(), spec.display, fontSizeOf(spec), normalizeHexColor(spec.color), target)) as
    | { omml: string; linear: string; fingerprint: string }
    | { error: string }
  if ('error' in out) throw new Error(out.error)
  return out
}

export interface LatexSnippet {
  label: string
  insert: string
  title: string
}

export const LATEX_SNIPPETS: LatexSnippet[] = [
  { label: 'a/b', insert: '\\frac{a}{b}', title: 'Fraction' },
  { label: '√x', insert: '\\sqrt{x}', title: 'Square root' },
  { label: 'xⁿ', insert: 'x^{n}', title: 'Superscript / power' },
  { label: 'xᵢ', insert: 'x_{i}', title: 'Subscript' },
  { label: '∑', insert: '\\sum_{i=1}^{n} x_i', title: 'Summation' },
  { label: '∫', insert: '\\int_{a}^{b} f(x)\\,dx', title: 'Integral' },
  { label: 'lim', insert: '\\lim_{x \\to \\infty}', title: 'Limit' },
  { label: '[ ]', insert: '\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}', title: '2×2 Matrix' },
  { label: '±', insert: '\\pm', title: 'Plus-minus' },
  { label: 'α β', insert: '\\alpha + \\beta', title: 'Greek letters' },
]
