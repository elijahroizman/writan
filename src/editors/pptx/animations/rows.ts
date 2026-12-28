// A slide's animations as the inspector lists them: the ones on each paragraph of a text, one after another,
// are one row.

import type { AnimationBuild, AnimationSequence, EffectPlace, SlideEffect } from '../../../engine/slides/engine'

export interface Row {
  places: EffectPlace[]
  /** How the chart or diagram it's on comes in, when that's by its parts. */
  build?: Exclude<AnimationBuild, 'whole'>
  /** The first of them. */
  effect: SlideEffect
  trigger?: string
  /** The slideshow click it starts on. */
  click?: number
}

const follows = (a: SlideEffect, b: SlideEffect) =>
  ((!!a.paragraphs && !!b.paragraphs && b.paragraphs[0] > a.paragraphs[1]) || (!!a.part && !!b.part && (a.part === 'bg' || a.build === b.build) && b.part !== 'bg')) && a.frame === b.frame && a.class === b.class && a.preset === b.preset && a.subtype === b.subtype

export function rowsOf(sequences: readonly AnimationSequence[]): Row[] {
  const rows: Row[] = []
  sequences.forEach(({ trigger, effects }, s) => {
    let clicks = 0
    effects.forEach((effect, i) => {
      const click = !trigger && effect.start === 'click' ? ++clicks : undefined
      const last = rows.at(-1)
      if (i && last && follows(effects[i - 1], effect)) {
        last.places.push([s, i])
        // What's behind the parts doesn't say which they are.
        last.build = effect.build === 'each' && effects[last.places[0][1]].start !== 'with' && (effect.start === 'with' || last.build === 'level') ? 'level' : effect.build
      } else rows.push({ places: [[s, i]], effect, trigger, click, build: effect.build })
    })
  })
  return rows
}

const has = (row: Row, places: readonly EffectPlace[]) => row.places.some(([s, i]) => places.some((p) => p[0] === s && p[1] === i))

/** The row being worked on: the one picked, or else the first on what's selected. */
export function pickedRow(rows: readonly Row[], picked: readonly EffectPlace[], selected: readonly string[]): Row | undefined {
  const row = rows.find((r) => has(r, picked))
  if (row && (!row.effect.frame || selected.includes(row.effect.frame))) return row
  return rows.find((r) => r.effect.frame && selected.includes(r.effect.frame))
}

/** Where the effects at `picked` are after someone else, or undo, changed the list. */
export function placesAfter(was: readonly AnimationSequence[], now: readonly AnimationSequence[], picked: readonly EffectPlace[]): EffectPlace[] {
  return picked.flatMap(([s, i]): EffectPlace[] => {
    const e = was[s]?.effects[i]
    if (!e) return []
    const like = (o: SlideEffect | undefined) => !!o && o.frame === e.frame && o.class === e.class && o.preset === e.preset && o.part === e.part && String(o.paragraphs) === String(e.paragraphs)
    if (like(now[s]?.effects[i])) return [[s, i]]
    const all = now.flatMap((q, a) => q.effects.flatMap((o, b): EffectPlace[] => (like(o) ? [[a, b]] : [])))
    return all.sort((a, b) => Math.abs(a[1] - i) - Math.abs(b[1] - i)).slice(0, 1)
  })
}

/** What's being done with animations in a deck's tab, for the inspector and the slide. */
export interface Animating {
  picked: EffectPlace[]
  /** Those playing on the slide, or all of them. A new one each time. */
  playing: { places: EffectPlace[] | null } | null
  /** The shapes whose path is being drawn, and the effects it's for, if they're there already. */
  drawing: { frames: string[]; places: EffectPlace[] | null } | null
}

export const NOT_ANIMATING: Animating = { picked: [], playing: null, drawing: null }

export interface AnimatingProps {
  state: Animating
  onState: (change: Partial<Animating>) => void
}
