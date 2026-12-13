// The math font (Latin Modern Math, an OpenType font with a MATH table) that Word, slides,
// Markdown and the equation editor lay out and draw equations with (crates/office-math). It's
// about 700 KB, so it's fetched the first time something shows an equation, and then kept.

import fontUrl from '../engine/fonts/math/latinmodern-math.otf?url'

let bytes: Promise<Uint8Array> | null = null

/** The math font's bytes, fetched once. A failed fetch is tried again next time. */
export function mathFont(): Promise<Uint8Array> {
  bytes ??= fetch(fontUrl)
    .then((res) => {
      if (!res.ok) throw new Error(`Couldn't load the math font: ${res.status}`)
      return res.arrayBuffer()
    })
    .then((b) => new Uint8Array(b))
    .catch((err: unknown) => {
      bytes = null
      throw err
    })
  return bytes
}

/** A WebAssembly module that draws equations: Word's, slides' or the math module. */
export interface MathModule {
  setMathFont(bytes: Uint8Array): boolean
  hasMathFont(): boolean
  mathFontWanted(): boolean
}

/** Gives `module` the math font unless it has it already. Fails if the font can't be read. */
export async function giveMathFont(module: MathModule) {
  if (module.hasMathFont()) return
  const b = await mathFont()
  if (module.hasMathFont() || module.setMathFont(b)) return
  // Bytes that aren't a math font: fetch again next time rather than keep them.
  bytes = null
  throw new Error("The math font couldn't be read.")
}

/** Documents waiting for a module's font, each with what lays it out again. */
const waiting = new Map<MathModule, Set<() => void>>()

/**
 * Sends `module` the math font if it laid out an equation without it, then runs `ready` so the
 * document is laid out again with built-up math. Until then the equation shows as text. Every
 * document that asks while the font is on its way is laid out again once when it arrives, so
 * each passes the same `ready` every time.
 */
export function sendMathFontIfWanted(module: MathModule, ready: () => void) {
  const pending = waiting.get(module)
  if (pending) {
    pending.add(ready)
    return
  }
  if (!module.mathFontWanted()) return
  const readies = new Set([ready])
  waiting.set(module, readies)
  void giveMathFont(module).then(
    () => {
      // Done waiting before laying out again: a layout asks again, and now has the font.
      waiting.delete(module)
      for (const f of readies) f()
    },
    () => waiting.delete(module),
  )
}
