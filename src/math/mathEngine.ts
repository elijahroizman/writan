// Equations outside Word and slides: Markdown's `$…$` and the equation editor's preview and
// output come from the math module (crates/office-math-wasm), the same layout and font Word and
// slides use, so an equation looks the same everywhere. Loaded the first time one is shown.

import wasmUrl from './wasm/office_math_wasm_bg.wasm?url'
import { mathFont } from './mathFont'

type MathWasm = typeof import('./wasm/office_math_wasm')

let ready: Promise<MathWasm> | null = null
let loaded: MathWasm | null = null

async function compileWasm(url: string): Promise<WebAssembly.Module> {
  if (typeof WebAssembly.compileStreaming === 'function') {
    try {
      return await WebAssembly.compileStreaming(fetch(url))
    } catch (err) {
      if (!(err instanceof TypeError) || !/MIME|content-type/i.test(err.message)) throw err
    }
  }
  const res = await fetch(url)
  if (!res.ok) throw new Error(`failed to fetch Wasm: ${res.status} ${res.statusText} fetching '${url}'`)
  return await WebAssembly.compile(await res.arrayBuffer())
}

/** The math module with its font, loaded once (WASM compile, JS glue and font fetch in parallel). */
export function loadMath(): Promise<MathWasm> {
  if (!ready) {
    const wasmModule = compileWasm(wasmUrl)
    wasmModule.catch(() => {})
    ready = Promise.all([import('./wasm/office_math_wasm'), wasmModule, mathFont()])
      .then(async ([m, compiled, font]) => {
        await m.default({ module_or_path: compiled })
        m.setMathFont(font)
        loaded = m
        return m
      })
      .catch((err) => {
        ready = null
        throw err
      })
  }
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
export function texSvg(
  m: MathWasm,
  tex: string,
  display: boolean,
  size: number,
  color: string,
  alignBaseline = true,
): MathSvg | { error: string } {
  const raw = m.texToSvg(tex, display, size, color, alignBaseline)
  if (raw.charCodeAt(0) === 0x21 /* ! */) return { error: raw.slice(1) }
  const nl = raw.indexOf('\n')
  const parts = raw.slice(0, nl).split(' ')
  return { svg: raw.slice(nl + 1), width: +parts[0], height: +parts[1], depth: +parts[2] }
}

/** TeX as Office Math for Word or a slide, or an error to show. */
export function texOmml(
  m: MathWasm,
  tex: string,
  display: boolean,
  fontSizePt: number,
  color: string,
  target: 'word' | 'slides',
): { omml: string; linear: string; fingerprint: string } | { error: string } {
  const raw = m.texToOmml(tex, display, fontSizePt, color, target)
  if (raw.charCodeAt(0) === 0x21 /* ! */) return { error: raw.slice(1) }
  const nl = raw.indexOf('\n')
  const space = raw.indexOf(' ')
  const fpLen = +raw.slice(0, space)
  const linLen = +raw.slice(space + 1, nl)
  const start = nl + 1
  const fingerprint = raw.slice(start, start + fpLen)
  const linear = raw.slice(start + fpLen, start + fpLen + linLen)
  const omml = raw.slice(start + fpLen + linLen)
  return { omml, linear, fingerprint }
}
