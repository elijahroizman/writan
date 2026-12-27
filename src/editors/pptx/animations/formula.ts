// The sums in an animation's markup, such as `#ppt_y-sin(pi*$)/3`: `#ppt_y` is where the shape is on the slide,
// `ppt_y` where it is now, both for its middle, as shares of the slide, and `$` how far along it is.

export type Names = Record<string, number>
export type Calc = (names: Names) => number

const FUNCTIONS: Record<string, (...a: number[]) => number> = {
  sin: Math.sin, cos: Math.cos, tan: Math.tan, asin: Math.asin, acos: Math.acos, atan: Math.atan,
  abs: Math.abs, sqrt: Math.sqrt, exp: Math.exp, ln: Math.log, log: Math.log10, min: Math.min, max: Math.max,
  floor: Math.floor, ceil: Math.ceil, round: Math.round,
}

/** What some text works out to, given what its names are. 0 for what isn't a sum. */
export function calculation(text: string): Calc {
  const tokens = text.match(/\d*\.?\d+(?:[eE][-+]?\d+)?|[#A-Za-z_][\w.]*|[-+*/^(),$]/g) ?? []
  let i = 0
  const take = (t: string) => tokens[i] === t && !!++i
  const sum = (): Calc => {
    let left = product()
    for (;;) {
      const a = left
      if (take('+')) { const b = product(); left = (n) => a(n) + b(n) }
      else if (take('-')) { const b = product(); left = (n) => a(n) - b(n) }
      else return left
    }
  }
  const product = (): Calc => {
    let left = signed()
    for (;;) {
      const a = left
      if (take('*')) { const b = signed(); left = (n) => a(n) * b(n) }
      else if (take('/')) { const b = signed(); left = (n) => a(n) / b(n) }
      else return left
    }
  }
  const signed = (): Calc => {
    if (take('-')) { const a = signed(); return (n) => -a(n) }
    if (take('+')) return signed()
    const a = one()
    if (!take('^')) return a
    const b = signed()
    return (n) => a(n) ** b(n)
  }
  const one = (): Calc => {
    const t = tokens[i++]
    if (t === undefined) throw new Error('unfinished')
    if (t === '(') {
      const a = sum()
      if (!take(')')) throw new Error('unclosed')
      return a
    }
    if (/^[\d.]/.test(t)) return () => Number(t)
    if (t === 'pi') return () => Math.PI
    if (t === 'e') return () => Math.E
    const f = FUNCTIONS[t]
    if (f && take('(')) {
      const args = [sum()]
      while (take(',')) args.push(sum())
      if (!take(')')) throw new Error('unclosed')
      return (n) => f(...args.map((a) => a(n)))
    }
    return (n) => n[t] ?? 0
  }
  try {
    const all = sum()
    if (i < tokens.length) return () => 0
    return (n) => {
      const v = all(n)
      return Number.isFinite(v) ? v : 0
    }
  } catch {
    return () => 0
  }
}
