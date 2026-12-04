// A small property-test runner: seeded generators that shrink a failure to a small counterexample.
// PROP_CASES sets the cases per property (default 200) and PROP_SEED the seed (default fixed, so a
// run is repeatable). A failure names the seed to run it again.
//
// A generator is { gen(rng, size) → raw, shrink(raw) → smaller raws, view(raw) → value }. The
// property sees `view(raw)`; shrinking works on raws, so mapped generators shrink too.

import { test } from 'node:test'

export const CASES = Number(process.env.PROP_CASES) || 200
export const SEED = (Number(process.env.PROP_SEED) || 0x5eed) >>> 0

/** mulberry32: a fast, seedable 32-bit generator. */
export function rng(seed) {
  let a = seed >>> 0
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = Math.imul(a ^ (a >>> 15), 1 | a)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
  return { next, int: (lo, hi) => lo + Math.floor(next() * (hi - lo + 1)), pick: (xs) => xs[Math.floor(next() * xs.length)] }
}

const plain = (gen, shrink = () => []) => ({ gen, shrink, view: (raw) => raw })

export const constant = (v) => plain(() => v)

/** Integers in [lo, hi], shrinking toward the one nearest 0. */
export const int = (lo, hi) => {
  const target = Math.min(Math.max(0, lo), hi)
  return plain((r) => r.int(lo, hi), function* (v) {
    if (v === target) return
    yield target
    for (let d = Math.trunc((v - target) / 2); d !== 0; d = Math.trunc(d / 2)) yield v - d
    yield v - Math.sign(v - target)
  })
}

export const bool = () => plain((r) => r.next() < 0.5, function* (v) { if (v) yield false })

/** Floats in [min, max], with NaN, ±Infinity, ±0 and the ends now and then if `special`. */
export const float = (min = -1e6, max = 1e6, special = true) => plain(
  (r) => (special && r.next() < 0.15 ? r.pick([NaN, Infinity, -Infinity, 0, -0, min, max, Number.MIN_VALUE]) : min + r.next() * (max - min)),
  function* (v) {
    if (Object.is(v, 0)) return
    const zero = Math.min(Math.max(0, min), max)
    if (!Number.isFinite(v) || v !== zero) yield zero
    if (Number.isFinite(v) && Math.trunc(v) !== v) yield Math.trunc(v)
    if (Number.isFinite(v) && Math.abs(v / 2 - zero) < Math.abs(v - zero)) yield v / 2
  },
)

/** One of `xs`, shrinking toward the first. */
export const elements = (xs) => ({ gen: (r) => r.int(0, xs.length - 1), shrink: function* (i) { for (let j = 0; j < i; j++) yield j }, view: (i) => xs[i] })

/** Arrays of up to `max` items (fewer while `size` is small), shrinking by dropping and then by shrinking items. */
export const array = (item, max = 20, min = 0) => ({
  gen: (r, size) => Array.from({ length: r.int(min, Math.max(min, Math.min(max, size))) }, () => item.gen(r, size)),
  shrink: function* (xs) {
    for (let n = xs.length - min; n >= 1; n = Math.floor(n / 2)) for (let i = 0; i + n <= xs.length; i += n) yield [...xs.slice(0, i), ...xs.slice(i + n)]
    for (let i = 0; i < xs.length; i++) for (const s of item.shrink(xs[i])) yield [...xs.slice(0, i), s, ...xs.slice(i + 1)]
  },
  view: (xs) => xs.map(item.view),
})

/** Strings of characters from `chars` (a string or array of strings), shrinking like arrays. */
export const string = (chars, max = 20, min = 0) => map(array(elements([...chars]), max, min), (cs) => cs.join(''))

/** Any well-formed Unicode text: mostly ASCII, some Latin, CJK, astral and the odd control. */
export const unicode = (max = 20) => map(array(oneOf(int(0x20, 0x7e), int(0, 0x1f), int(0xa0, 0x24f), int(0x4e00, 0x4e40), int(0x1f600, 0x1f64f), int(0xe000, 0xe010)), max), (cps) => String.fromCodePoint(...cps))

export const tuple = (...items) => ({
  gen: (r, size) => items.map((g) => g.gen(r, size)),
  shrink: function* (raws) { for (let i = 0; i < items.length; i++) for (const s of items[i].shrink(raws[i])) yield raws.map((x, j) => (j === i ? s : x)) },
  view: (raws) => raws.map((x, i) => items[i].view(x)),
})

export const record = (shape) => map(tuple(...Object.values(shape)), (vs) => Object.fromEntries(Object.keys(shape).map((k, i) => [k, vs[i]])))

/** One of the generators, shrinking toward earlier ones' simplest values and within its own. */
export const oneOf = (...gens) => ({
  gen: (r, size) => { const i = r.int(0, gens.length - 1); return [i, gens[i].gen(r, size)] },
  shrink: function* ([i, raw]) { for (let j = 0; j < i; j++) yield [j, gens[j].gen(rng(0), 0)]; for (const s of gens[i].shrink(raw)) yield [i, s] },
  view: ([i, raw]) => gens[i].view(raw),
})

export const map = (g, f) => ({ ...g, view: (raw) => f(g.view(raw)) })

function show(v) {
  return JSON.stringify(v, (_, x) =>
    typeof x === 'number' && !Number.isFinite(x) ? String(x) : Object.is(x, -0) ? '-0' : ArrayBuffer.isView(x) ? Array.from(x) : x instanceof Set ? [...x] : x instanceof Map ? [...x] : x)
}

function hash(text) {
  let h = 2166136261
  for (const c of text) h = Math.imul(h ^ c.codePointAt(0), 16777619)
  return h >>> 0
}

/** Runs `prop` on `cases` values of `g`; a failure shrinks, then throws with the counterexample. */
export function check(name, g, prop, { cases = CASES, seed = SEED } = {}) {
  const r = rng(seed ^ hash(name))
  const fails = (raw) => { try { return prop(g.view(raw)) === false ? new Error('property returned false') : null } catch (e) { return e } }
  for (let i = 0; i < cases; i++) {
    let raw = g.gen(r, Math.min(100, Math.ceil(((i + 1) * 100) / cases)))
    let error = fails(raw)
    if (!error) continue
    for (let steps = 0, shrunk = true; shrunk && steps < 2000; steps++) {
      shrunk = false
      for (const s of g.shrink(raw)) {
        const e = fails(s)
        if (e) { raw = s; error = e; shrunk = true; break }
      }
    }
    throw new Error(`${name}: failed on case ${i + 1} (PROP_SEED=${seed})\ncounterexample: ${show(g.view(raw))}\n${error?.stack ?? error}`)
  }
}

/** A node:test test that checks a property. */
export const property = (name, g, prop, options) => test(name, () => check(name, g, prop, options))
