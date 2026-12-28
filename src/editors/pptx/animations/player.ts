// Plays a slide's animations on its drawing. What each shape looks like at a moment is worked out from the
// behaviors of its effects so far (markup.ts), and handed to the browser as keyframes.

import { fromHsl, resolved, toHsl, type Palette, type Rgb } from './colors'
import type { Behavior, Timed } from './markup'
import { along } from './motionPath'
import { readPath } from '../../../engine/freeform/path'
import { reveal, type Shown } from './reveal'
import { hiddenFirst, hiding, lastsPlayed, type AnimationStep, type PlayedEffect } from './steps'

/** The slide being played: its size in pixels, and its theme's colors. */
export interface Stage {
  width: number
  height: number
  theme: Palette
}

interface Box { x: number; y: number; w: number; h: number }
type Tint = { to: Rgb | null; by: { space: 'rgb' | 'hsl'; parts: [number, number, number] } | null; share: number }

/** How something looks: its middle and size as shares of the slide, and the rest beside how it's drawn. */
interface Look {
  x: number
  y: number
  w: number
  h: number
  turn: number
  shear: number
  scale: [number, number]
  opacity: number
  visible: boolean
  shown: Shown
  tints: Record<string, Tint[]>
  text: Record<string, string>
}

// ── Time

/** How far along something is, `t` milliseconds after its start, or null when it isn't on. */
function progress(b: Timed, t: number, duration = b.duration): number | null {
  if (t < b.delay) return null
  const time = t - b.delay
  if (duration === Infinity) return 1
  const cycle = duration * (b.reverses ? 2 : 1)
  const end = cycle * b.repeat
  if (time >= end) return b.holds ? (b.reverses ? 0 : 1) : null
  const within = cycle > 0 ? time % cycle : 0
  let p = duration > 0 ? Math.min(1, within <= duration ? within / duration : (cycle - within) / duration) : 1
  if (b.warp && b.warp.length > 1) {
    const i = Math.max(1, b.warp.findIndex(([at]) => at >= p))
    const [[a, va], [z, vz]] = [b.warp[i - 1], b.warp[i]]
    p = z > a ? va + ((vz - va) * (p - a)) / (z - a) : vz
  }
  return eased(p, b.accelerate, b.decelerate)
}

/** Speeding up over the first `a` of the time, and slowing down over the last `d`. */
function eased(p: number, a: number, d: number): number {
  if (!a && !d) return p
  if (a + d > 1) [a, d] = [a / (a + d), d / (a + d)]
  const rate = 1 / (1 - a / 2 - d / 2)
  if (p < a) return (rate * p * p) / (2 * a)
  if (p <= 1 - d) return rate * (p - a / 2)
  const left = 1 - p
  return 1 - (rate * left * left) / (2 * d)
}

// ── Looks

function first(box: Box, stage: Stage, visible: boolean): Look {
  return { x: (box.x + box.w / 2) / stage.width, y: (box.y + box.h / 2) / stage.height, w: box.w / stage.width, h: box.h / stage.height, turn: 0, shear: 0, scale: [1, 1], opacity: 1, visible, shown: {}, tints: {}, text: {} }
}

const mix = (a: number, b: number, p: number) => a + (b - a) * p

function apply(b: Behavior, p: number, look: Look, was: Look, home: Look, stage: Stage) {
  switch (b.does) {
    case 'set':
      if (b.attribute === 'style.visibility') look.visible = b.to !== 'hidden'
      else if (b.attribute === 'style.opacity') look.opacity = Number(b.to) || 0
      else if (b.attribute.startsWith('style.')) look.text[b.attribute] = b.to
      break
    case 'blink':
      look.visible = b.steps.findLast((s) => s.at <= p)?.visible ?? look.visible
      break
    case 'number': {
      const names = { '#ppt_x': home.x, '#ppt_y': home.y, '#ppt_w': home.w, '#ppt_h': home.h, '#ppt_r': 0, ppt_x: was.x, ppt_y: was.y, ppt_w: was.w, ppt_h: was.h, ppt_r: was.turn, r: was.turn, xshear: was.shear }
      let v: number
      if (b.by) v = b.by(names) * p
      else {
        let i = b.steps.findLastIndex((s) => s.at <= p)
        if (i < 0) i = 0
        const [a, z] = [b.steps[i], b.steps[i + 1]]
        if (!a) return
        const share = z && !b.jumps ? (p - a.at) / (z.at - a.at || 1) : 0
        const raw = mix(a.value(names), z ? z.value(names) : a.value(names), share)
        v = a.formula ? a.formula({ ...names, $: raw }) : raw
      }
      const put = (key: 'x' | 'y' | 'w' | 'h' | 'turn' | 'shear' | 'opacity') => (look[key] = b.adds ? look[key] + v : v)
      if (b.attribute === 'ppt_x') put('x')
      else if (b.attribute === 'ppt_y') put('y')
      else if (b.attribute === 'ppt_w') put('w')
      else if (b.attribute === 'ppt_h') put('h')
      else if (['r', 'ppt_r', 'style.rotation'].includes(b.attribute)) put('turn')
      else if (b.attribute === 'xshear') put('shear')
      else if (b.attribute === 'style.opacity') put('opacity')
      break
    }
    case 'show': {
      const shown = reveal(b.filter, p, b.out)
      look.shown = { ...look.shown, ...shown, opacity: (look.shown.opacity ?? 1) * (shown.opacity ?? 1) }
      break
    }
    case 'scale': {
      // To a size, from the one it is; or by some, on top of what else does.
      const { by, to } = b
      const from = b.from ?? look.scale
      look.scale = [0, 1].map((i) => (to ? mix(from[i], to[i], p) : look.scale[i] * mix(1, by?.[i] ?? 1, p))) as [number, number]
      break
    }
    case 'turn':
      if (b.to != null) look.turn = mix(b.from ?? look.turn, b.to, p)
      else look.turn += (b.from ?? 0) + (b.by ?? 0) * p
      break
    case 'move': {
      const [dx, dy] = place(b.path, stage.width / stage.height)(p)
      look.x = home.x + dx
      look.y = home.y + dy
      break
    }
    case 'color': {
      const key = b.attribute.toLowerCase()
      const tint = { to: b.to ? resolved(b.to, stage.theme) : null, by: b.by, share: p }
      look.tints[key] = [...(look.tints[key] ?? []), tint]
    }
  }
}

const places = new Map<string, (share: number) => [number, number]>()
function place(path: string, aspect: number) {
  const key = `${aspect}:${path}`
  let hit = places.get(key)
  if (!hit) {
    if (places.size >= 50) places.clear()
    places.set(key, (hit = along(readPath(path), aspect)))
  }
  return hit
}

/** `was` with an effect on it, `t` milliseconds after it starts. */
function during({ motion, duration }: PlayedEffect, t: number, was: Look, home: Look, stage: Stage): Look {
  // The effect's own time: again and again, there and back, faster and slower.
  const over = t >= duration * motion.repeat
  const cycle = motion.reverses ? duration / 2 : duration
  let own = over ? duration : duration > 0 ? t % duration : 0
  if (own > cycle) own = duration - own
  if (cycle > 0) own = eased(Math.min(1, own / cycle), motion.accelerate, motion.decelerate) * cycle
  const look: Look = { ...was, shown: { ...was.shown }, tints: { ...was.tints }, text: { ...was.text } }
  if (over && !motion.holds && !motion.behaviors.some((b) => b.holds)) return look
  const run = (b: Behavior, time: number, on: Look) => {
    const p = progress(b, time)
    if (p !== null) apply(b, p, on, b.does === 'number' && b.follows ? before(b) : was, home, stage)
  }
  /** How it looked when `b` started. */
  const before = (b: Behavior): Look => {
    const then = { ...was }
    for (const other of motion.behaviors) if (other.does === 'number' && other.delay < b.delay) run(other, b.delay, then)
    return then
  }
  for (const b of motion.behaviors) run(b, own, look)
  return look
}

/** As it's left once it has played, all of it that stays. */
function after(e: PlayedEffect, was: Look, home: Look, stage: Stage): Look {
  return { ...during({ ...e, motion: { ...e.motion, repeat: 1 } }, e.duration + 1, was, home, stage), shown: {} }
}

// ── Colors

function tinted(base: Rgb, tints: readonly Tint[]): string {
  let c = base
  for (const { to, by, share } of tints) {
    let end = to ?? c
    if (by?.space === 'rgb') end = c.map((v, i) => Math.max(0, Math.min(255, v + by.parts[i] * 255))) as Rgb
    else if (by) {
      const [h, s, l] = toHsl(c)
      end = fromHsl([h + by.parts[0], s + by.parts[1], l + by.parts[2]])
    }
    c = c.map((v, i) => mix(v, end[i], share)) as Rgb
  }
  return `rgb(${c.map(Math.round).join(',')})`
}

/** The parts of a drawing whose color is a shape's fill, its outline or its text. */
interface Painted {
  el: HTMLElement | SVGElement
  attribute: string
  property: string
  base: Rgb
  /** Its own inline style for it. */
  drawn: string
}

/** What colors a part of a drawing. One that dims all of it (`ppt_c`) leaves the text on a filled shape readable. */
function tintsOf(all: readonly Painted[], look: Look, p: Painted): Tint[] | undefined {
  const own = look.tints[p.attribute]
  const dims = look.tints.ppt_c
  if (!dims || (p.attribute === 'style.color' && all.some((o) => o.attribute === 'fillcolor'))) return own
  return [...(own ?? []), ...dims]
}

/** The spans of a drawing's text, itself when it's a word or letter of it. */
const spansOf = (el: HTMLElement) => (el.localName === 'span' ? [el] : [...el.querySelectorAll<HTMLElement>('span')])

function paintedParts(root: HTMLElement): Painted[] {
  const out: Painted[] = []
  const rgb = (text: string): Rgb | null => {
    const m = /^rgba?\((\d+), (\d+), (\d+)/.exec(text)
    return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : null
  }
  const view = root.ownerDocument.defaultView ?? window
  // A chart and a picture keep their own, except a part of one that's animated by itself.
  const inside = !!root.parentElement?.closest('[data-id="chart"]')
  for (const el of [...spansOf(root), ...root.querySelectorAll<HTMLElement | SVGElement>('svg.pa path, .rc')]) {
    if (el.closest('.im') || (!inside && el.closest('[data-id="chart"]'))) continue
    const style = view.getComputedStyle(el)
    const add = (attribute: string, property: string, text: string) => {
      const base = rgb(text)
      if (base && text !== 'rgba(0, 0, 0, 0)') out.push({ el, attribute, property, base, drawn: (el.style as unknown as Record<string, string>)[property] })
    }
    if (el.localName === 'span') add('style.color', 'color', style.color)
    else if (el.localName === 'path') {
      add('fillcolor', 'fill', style.fill)
      add('stroke.color', 'stroke', style.stroke)
    } else add('fillcolor', 'backgroundColor', style.backgroundColor)
  }
  return out
}

const TEXT: Record<string, (v: string) => [string, string] | null> = {
  'style.fontWeight': (v) => ['fontWeight', v],
  'style.fontStyle': (v) => ['fontStyle', v],
  'style.textDecorationUnderline': (v) => (v === 'true' ? ['textDecorationLine', 'underline'] : null),
}

// ── On the page

/** What a look is in CSS. `base` is the transform it's drawn with: its own turn and flips. */
function css(look: Look, home: Look, base: string, stage: Stage): { transform: string; opacity: string; clipPath: string; visibility: string } {
  const [w, h] = [home.w ? look.w / home.w : 1, home.h ? look.h / home.h : 1]
  const [sx, sy] = [w * look.scale[0], h * look.scale[1]]
  const [dx, dy] = [(look.x - home.x) * stage.width, (look.y - home.y) * stage.height]
  const n = (v: number) => Number(v.toFixed(4))
  const parts: string[] = []
  if (dx || dy) parts.push(`translate(${n(dx)}px,${n(dy)}px)`)
  if (look.turn) parts.push(`rotate(${n(look.turn)}deg)`)
  if (base) parts.push(base)
  const slide = look.shown.slide
  if (slide) parts.push(`translate(${n(slide[0] * 100)}%,${n(slide[1] * 100)}%)`)
  if (look.shear) parts.push(`skewX(${n(-Math.atan(look.shear) * (180 / Math.PI))}deg)`)
  if (sx !== 1 || sy !== 1) parts.push(`scale(${n(sx)},${n(sy)})`)
  return {
    transform: parts.join(' ') || 'none',
    opacity: String(n(Math.max(0, Math.min(1, look.opacity * (look.shown.opacity ?? 1))))),
    clipPath: look.shown.clip ?? 'none',
    visibility: look.visible ? 'visible' : 'hidden',
  }
}

/** Where an element is on the slide, in slide pixels. */
function slideBox(el: HTMLElement): Box {
  let x = 0
  let y = 0
  for (let at: HTMLElement | null = el; at && !at.classList.contains('slide-surface'); at = at.offsetParent as HTMLElement | null) {
    x += at.offsetLeft
    y += at.offsetTop
  }
  return { x, y, w: el.offsetWidth, h: el.offsetHeight }
}

interface Actor {
  /** What of the slide it is, or is a piece of. */
  id: string
  el: HTMLElement
  base: string
  home: Look
  look: Look
  painted: Painted[] | null
}

function dress(actor: Actor, stage: Stage) {
  const { el, base, home, look } = actor
  const now = css(look, home, base, stage)
  el.style.transform = now.transform === 'none' ? '' : now.transform
  el.style.opacity = now.opacity === '1' ? '' : now.opacity
  el.style.clipPath = ''
  el.style.visibility = look.visible ? '' : 'hidden'
  if (!Object.keys(look.tints).length && !Object.keys(look.text).length && !actor.painted) return
  actor.painted ??= paintedParts(el)
  for (const p of actor.painted) {
    const tints = tintsOf(actor.painted, look, p)
    ;(p.el.style as unknown as Record<string, string>)[p.property] = tints ? tinted(p.base, tints) : p.drawn
  }
  for (const [name, css] of Object.entries(TEXT)) {
    const put = look.text[name] === undefined ? null : css(look.text[name])
    if (put) spansOf(el).forEach((s) => ((s.style as unknown as Record<string, string>)[put[0]] = put[1]))
  }
}

/** More of a text's letters than this play a word at a time. */
const MOST_PIECES = 400
/** Scripts whose letters are written joined. */
const JOINED = /[\p{Script=Arabic}\p{Script=Syriac}\p{Script=Mongolian}\p{Script=Devanagari}\p{Script=Bengali}]/u

/** A shape cut up into what's drawn round its text and each word or letter of that, until `restore`. */
function piecesOf(el: HTMLElement, by: 'words' | 'letters'): { pieces: HTMLElement[]; restore: () => void } | null {
  const spans = [...el.querySelectorAll<HTMLElement>('span')].filter((s) => !s.childElementCount && s.textContent?.trim() && !s.closest('.im, [data-id="chart"]'))
  if (!spans.length) return null
  const long = spans.reduce((n, s) => n + s.textContent!.length, 0) > MOST_PIECES
  const pieces: HTMLElement[] = []
  const texts = spans.map((s) => s.textContent!)
  spans.forEach((span, i) => {
    const words = texts[i].split(/(\s+)/)
    const parts = words.flatMap((w) => (by === 'words' || long || JOINED.test(w) || !w.trim() ? [w] : [...new Intl.Segmenter().segment(w)].map((g) => g.segment)))
    span.replaceChildren(
      ...parts.filter(Boolean).map((part) => {
        if (!part.trim()) return part
        const piece = span.ownerDocument.createElement('span')
        piece.style.display = 'inline-block'
        piece.textContent = part
        pieces.push(piece)
        return piece
      }),
    )
  })
  return { pieces, restore: () => spans.forEach((span, i) => (span.textContent = texts[i])) }
}

/** The most keyframes for one shape in one step. */
const MOST_FRAMES = 600

/**
 * Shows a drawn slide (`root` holds its `.slide-surface`) as it is after `done` animation steps; with
 * `play`, step `done` plays into that state. Returns a cleanup that stops what's playing.
 */
export function showSteps(root: HTMLElement, steps: readonly AnimationStep[], done: number, play: boolean, stage: Stage, finished?: () => void): () => void {
  const hidden = hiddenFirst(steps)
  const wanted = new Set(steps.flatMap((s) => s.effects.map((e) => e.target)))
  const actors = new Map<string, Actor>()
  const cast = (id: string, el: HTMLElement) => {
    if (!wanted.has(id)) return
    const home = first(slideBox(el), stage, true)
    actors.set(id, { id, el, base: el.style.transform, home, look: { ...home, visible: !hidden.has(id) }, painted: null })
  }
  root.querySelectorAll<HTMLElement>('.slide-surface > [data-id]').forEach((el) => {
    cast(el.dataset.id!, el)
    // Its paragraphs, or a chart's or diagram's parts.
    el.querySelectorAll<HTMLElement>('[data-id]').forEach((p) => cast(`${el.dataset.id}/${p.dataset.id}`, p))
  })
  // Everything these styles are changed on, as it was drawn: the same drawing is used for the next step.
  const styles = [...actors.values()].flatMap(({ el }) => [el, ...el.querySelectorAll<HTMLElement | SVGElement>('span, svg.pa path, .rc')].map((e) => [e, e.getAttribute('style')] as const))
  const undress = () => styles.forEach(([e, style]) => (style === null ? e.removeAttribute('style') : e.setAttribute('style', style)))
  const before = play && done > 0 ? done - 1 : done
  const put = (effects: readonly PlayedEffect[]) => {
    for (const e of effects) {
      const actor = actors.get(e.target)
      if (actor) actor.look = after(e, actor.look, actor.home, stage)
    }
  }
  steps.slice(0, before).forEach((s) => put(s.effects))
  const playing = play && done > 0 ? steps[done - 1] : undefined
  if (!playing) {
    actors.forEach((a) => dress(a, stage))
    return undress
  }
  const animations: Animation[] = []
  const loops: Animation[] = []
  const perform = (actor: Actor, effects: readonly PlayedEffect[]) => {
    const { el, base, home } = actor
    const start = actor.look
    const at = (t: number) =>
      effects.reduce((look, e) => {
        if (t < e.at) return look
        if (e.repeat === 0 || t - e.at < e.duration * e.repeat) return during(e, t - e.at, look, home, stage)
        return after(e, look, home, stage)
      }, start)
    dress(actor, stage)
    if (!effects.length) return
    /** Plays from `from` for `length`, once or again and again. */
    const run = (from: number, length: number, again: boolean) => {
      const n = Math.max(2, Math.min(MOST_FRAMES, Math.ceil(length / 16)))
      // A hair before the end: there, what it leaves takes over.
      const looks = Array.from({ length: n + 1 }, (_, i) => at(from + Math.min(length - 0.01, (length * i) / n)))
      const offsets = looks.map((_, i) => i / n)
      if (!again) {
        looks.push(at(from + length))
        offsets.push(1)
      }
      const timing: KeyframeAnimationOptions = { duration: length, delay: from, fill: 'forwards', iterations: again ? Infinity : 1 }
      const animate = (what: Element, frames: Keyframe[]) => {
        const animation = what.animate(frames, timing)
        animation.id = actor.id
        ;(again ? loops : animations).push(animation)
      }
      // While it plays, its frames say whether it shows.
      animate(el, looks.map((look, i) => ({ offset: offsets[i], ...css(look, home, base, stage) })))
      if (looks.some((l) => Object.keys(l.tints).length)) {
        actor.painted ??= paintedParts(el)
        for (const p of actor.painted) {
          const tints = looks.map((l) => tintsOf(actor.painted!, l, p))
          if (tints.some(Boolean)) animate(p.el, tints.map((t, i) => ({ offset: offsets[i], [p.property]: tinted(p.base, t ?? []) })))
        }
      }
      for (const name of Object.keys(TEXT)) {
        const put = looks.map((l) => (l.text[name] === undefined ? null : TEXT[name](l.text[name])))
        const [property, value] = put.find(Boolean) ?? []
        if (!property) continue
        spansOf(el).forEach((s) => {
          const own = (s.ownerDocument.defaultView ?? window).getComputedStyle(s) as unknown as Record<string, string>
          animate(s, put.map((v, i) => ({ offset: offsets[i], easing: 'steps(1)', [property]: v ? value : own[property] })))
        })
      }
    }
    const once = effects.filter((e) => e.repeat !== 0)
    const forever = effects.filter((e) => e.repeat === 0)
    // What goes on until the next click does so once the rest is over.
    const settled = Math.max(...once.map((e) => e.at + e.duration * e.repeat), ...forever.map((e) => e.at))
    const begins = Math.min(...effects.map((e) => e.at))
    if (settled > begins || !forever.length) run(begins, Math.max(1, settled - begins), false)
    if (forever.length) run(settled, Math.max(1, ...forever.map((e) => e.duration)), true)
  }
  const whole = new Map<string, () => void>()
  for (const [id, actor] of actors) {
    const effects = playing.effects.filter((e) => e.target === id)
    const [some] = effects.filter((e) => e.pieces)
    const cut = some && piecesOf(actor.el, some.pieces!.by)
    if (!cut) {
      if (effects.length) perform(actor, effects)
      else dress(actor, stage)
      continue
    }
    // Each word or letter plays all that's in pieces; the shape round them the rest, and when it shows.
    whole.set(id, cut.restore)
    const { by, backwards, spread } = some.pieces!
    const visible = actor.look.visible
    const all = effects.filter((e) => e.pieces?.by === by)
    const out = all.every((e) => e.class === 'exit') ? Math.max(...all.map((e) => e.at + lastsPlayed(e))) : null
    perform({ ...actor, look: { ...actor.look, visible: true } }, [...effects.filter((e) => !all.includes(e)), ...(out ? [hiding(id, out)] : [])])
    cut.pieces.forEach((el, i) => {
      const home = first(slideBox(el), stage, true)
      const at = cut.pieces.length > 1 ? ((backwards ? cut.pieces.length - 1 - i : i) * spread) / (cut.pieces.length - 1) : 0
      perform({ id, el, base: '', home, look: { ...home, visible }, painted: null }, all.map((e) => ({ ...e, at: e.at + at, pieces: undefined })))
    })
  }
  let stopped = false
  Promise.all(animations.map((a) => a.finished))
    .then(() => {
      if (stopped) return
      put(playing.effects.filter((e) => e.repeat !== 0))
      const over = [...actors].filter(([id]) => !playing.effects.some((e) => e.target === id && e.repeat === 0))
      over.forEach(([id]) => whole.get(id)?.())
      animations.forEach((a) => over.some(([id]) => id === a.id) && a.cancel())
      over.forEach(([, a]) => dress(a, stage))
      finished?.()
    })
    .catch(() => {})
  return () => {
    stopped = true
    whole.forEach((restore) => restore())
    animations.concat(loops).forEach((a) => a.cancel())
    undress()
  }
}
