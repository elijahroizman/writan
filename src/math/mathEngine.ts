// Equations outside Word and slides: Markdown's `$…$` and the equation editor's preview and
// output come from the math module (crates/office-math-wasm), the same layout and font Word and
// slides use, so an equation looks the same everywhere. Loaded the first time one is shown.

import wasmUrl from './wasm/office_math_wasm_bg.wasm?url'
import { mathFont } from './mathFont'

type MathWasm = typeof import('./wasm/office_math_wasm')

let ready: Promise<MathWasm> | null = null
let loaded: MathWasm | null = null

/** The math module with its font, loaded once. */
export function loadMath(): Promise<MathWasm> {
  ready ??= Promise.all([import('./wasm/office_math_wasm'), mathFont()])
    .then(async ([m, font]) => {
      await m.default({ module_or_path: wasmUrl })
      m.setMathFont(font)
      loaded = m
      return m
    })
    .catch((err) => {
      ready = null
      throw err
    })
  return ready
}

/** The math module if it's loaded already. */
export const mathModule = () => loaded

export interface MathSvg {
  svg: string
  width: number
  height: number
  /** How far the SVG reaches below the text baseline. */
  depth: number
}

/** TeX drawn as an SVG `size` pixels per em in `color` (any SVG colour), or an error to show. */
export function texSvg(m: MathWasm, tex: string, display: boolean, size: number, color: string): MathSvg | { error: string } {
  return JSON.parse(m.texToSvg(tex, display, size, color)) as MathSvg | { error: string }
}
