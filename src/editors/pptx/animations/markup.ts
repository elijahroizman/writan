// What an effect does, read from its PowerPoint markup (a `p:cTn`): the behaviors in it, each changing
// something about a shape over a stretch of time. Every effect is made of these, also ones Writan has no name
// for, so the player (player.ts) needs no list of effects.

import { calculation, type Calc } from './formula'

/** When a behavior runs, in milliseconds from the start of its effect. */
export interface Timed {
  delay: number
  /** Infinity for one that stays. */
  duration: number
  /** The shares of it spent speeding up and slowing down. */
  accelerate: number
  decelerate: number
  /** It plays backwards after. */
  reverses: boolean
  repeat: number
  /** What it did stays when it's over. */
  holds: boolean
  /** Time as it's felt: at each first number, how far along it is. */
  warp: [number, number][] | null
}

export type Behavior = Timed &
  (
    | { does: 'set'; attribute: string; to: string }
    | { does: 'blink'; steps: { at: number; visible: boolean }[] }
    | { does: 'number'; attribute: string; follows: boolean; adds: boolean; steps: { at: number; value: Calc; formula: Calc | null }[]; by: Calc | null; jumps: boolean }
    | { does: 'show'; filter: string; out: boolean }
    | { does: 'scale'; from: [number, number] | null; to: [number, number] | null; by: [number, number] | null }
    | { does: 'turn'; from: number | null; to: number | null; by: number | null }
    | { does: 'move'; path: string }
    | { does: 'color'; attribute: string; to: Element | null; by: { space: 'rgb' | 'hsl'; parts: [number, number, number] } | null }
  )

export interface Motion extends Timed {
  behaviors: Behavior[]
}

const child = (el: Element | null | undefined, name: string) => [...(el?.children ?? [])].find((e) => e.localName === name) ?? null
const num = (v: string | null | undefined, or = 0) => (v != null && Number.isFinite(Number(v)) ? Number(v) : or)
const yes = (v: string | null) => v === '1' || v === 'true'

function timed(node: Element | null, own: number): Timed {
  const dur = node?.getAttribute('dur')
  const cond = child(child(node, 'stCondLst'), 'cond')
  const warp = node?.getAttribute('tmFilter')
  const repeat = node?.getAttribute('repeatCount')
  return {
    delay: num(cond?.getAttribute('delay')),
    duration: dur === 'indefinite' ? Infinity : num(dur, own),
    accelerate: num(node?.getAttribute('accel')) / 100_000,
    decelerate: num(node?.getAttribute('decel')) / 100_000,
    reverses: yes(node?.getAttribute('autoRev') ?? null),
    repeat: repeat === 'indefinite' ? Infinity : Math.max(0.001, num(repeat, 1000) / 1000),
    holds: ['hold', 'freeze'].includes(node?.getAttribute('fill') ?? ''),
    warp: warp
      ? warp.split(';').map((p) => p.split(',').map(Number) as [number, number]).filter((p) => p.length === 2 && p.every(Number.isFinite))
      : null,
  }
}

/** A value in `p:val` or `p:to`: text, a number, or yes or no. */
function said(el: Element | null): string {
  return el?.firstElementChild?.getAttribute('val') ?? ''
}

const pair = (el: Element | null): [number, number] | null => el && [num(el.getAttribute('x'), 100_000) / 100_000, num(el.getAttribute('y'), 100_000) / 100_000]

function behavior(el: Element): Behavior | null {
  const common = child(el, 'cBhvr')
  const time = timed(child(common, 'cTn'), 0)
  const attribute = child(child(common, 'attrNameLst'), 'attrName')?.textContent?.trim() ?? ''
  const attr = (name: string) => el.getAttribute(name)
  switch (el.localName) {
    case 'set':
      return { ...time, does: 'set', attribute, to: said(child(el, 'to')) }
    case 'anim': {
      const list = [...(child(el, 'tavLst')?.children ?? [])]
      if (attribute === 'style.visibility') return { ...time, does: 'blink', steps: list.map((t) => ({ at: num(t.getAttribute('tm')) / 100_000, visible: said(child(t, 'val')) !== 'hidden' })) }
      const steps = list.map((t) => ({ at: num(t.getAttribute('tm')) / 100_000, value: calculation(said(child(t, 'val'))), formula: t.getAttribute('fmla') ? calculation(t.getAttribute('fmla')!) : null }))
      const [from, to, by] = ['from', 'to', 'by'].map((n) => (attr(n) == null ? null : calculation(attr(n)!)))
      if (!steps.length && to) steps.push({ at: 0, value: from ?? calculation(attribute), formula: null }, { at: 1, value: to, formula: null })
      const additive = common?.getAttribute('additive')
      // `ppt_y` is where the shape is when this starts, `#ppt_y` where it's drawn.
      const follows = time.delay > 0 && list.some((t) => /(^|[^#])ppt_/.test(said(child(t, 'val')) + ' ' + (t.getAttribute('fmla') ?? '')))
      return { ...time, does: 'number', attribute, follows, adds: additive === 'sum' || (!steps.length && !!by), steps, by: steps.length ? null : by, jumps: attr('calcmode') === 'discrete' }
    }
    case 'animEffect': {
      const filter = attr('filter') ?? ''
      // `image` changes a picture's look, which the `set` beside it does too.
      return filter === 'image' ? null : { ...time, does: 'show', filter, out: attr('transition') === 'out' }
    }
    case 'animScale':
      return { ...time, does: 'scale', from: pair(child(el, 'from')), to: pair(child(el, 'to')), by: pair(child(el, 'by')) }
    case 'animRot': {
      const [from, to, by] = ['from', 'to', 'by'].map((n) => (attr(n) == null ? null : num(attr(n)) / 60_000))
      return { ...time, does: 'turn', from, to, by }
    }
    case 'animMotion':
      return { ...time, does: 'move', path: attr('path') ?? '' }
    case 'animClr': {
      const by = child(el, 'by')?.firstElementChild
      const part = (n: string) => num(by?.getAttribute(n))
      const parts: [number, number, number] = by?.localName === 'hsl' ? [part('h') / 60_000, part('s') / 100_000, part('l') / 100_000] : [part('r') / 100_000, part('g') / 100_000, part('b') / 100_000]
      return { ...time, does: 'color', attribute, to: child(el, 'to')?.firstElementChild ?? null, by: by ? { space: by.localName === 'hsl' ? 'hsl' : 'rgb', parts } : null }
    }
    default:
      return null
  }
}

const read = new Map<string, Motion>()
/** Effects are the same few over and over, so the last ones read are kept. */
const MOST = 200

export function readEffect(markup: string): Motion {
  const hit = read.get(markup)
  if (hit) return hit
  const node = new DOMParser().parseFromString(markup, 'application/xml').documentElement
  const behaviors = node.localName === 'cTn' ? [...(child(node, 'childTnLst')?.children ?? [])].flatMap((el) => behavior(el) ?? []) : []
  const motion = { ...timed(node, 0), behaviors }
  if (read.size >= MOST) read.delete(read.keys().next().value!)
  read.set(markup, motion)
  return motion
}
