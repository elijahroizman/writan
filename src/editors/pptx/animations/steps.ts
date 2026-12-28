// What each click of a slideshow plays: a slide's animations (engine.animations) put on a timeline.

import type { AnimationSequence, SlideEffect } from '../../../engine/slides/engine'
import { readEffect, type Motion } from './markup'

/** An effect in a step. */
export interface PlayedEffect {
  /** What it's on: a frame (`"7"`), or one paragraph of its text (`"7/p1"`). */
  target: string
  class: string
  /** When it starts, from when its step does, and how long it takes, in milliseconds. */
  at: number
  duration: number
  /** How many times it plays, 0 for until the next click. */
  repeat: number
  motion: Motion
  /** Its text's words or letters play one after another, from the first to the last in `spread` milliseconds more. */
  pieces?: { by: 'words' | 'letters'; spread: number; backwards: boolean }
}

/** What one click plays; `auto` steps play by themselves after the one before. */
export interface AnimationStep {
  auto: boolean
  effects: PlayedEffect[]
  /** The frame whose click starts it, for an interactive sequence. */
  trigger?: string
}

export interface SlideSteps {
  /** The slide's own clicks'. */
  main: readonly AnimationStep[]
  /** What clicks on shapes play. */
  triggered: readonly AnimationStep[]
}

export const NO_STEPS: AnimationStep[] = []
export const NOTHING: SlideSteps = { main: NO_STEPS, triggered: NO_STEPS }

const lasts = (e: SlideEffect) => (e.durationMs + (e.spreadMs ?? 0)) * (e.repeat || 1)
/** How long an effect takes, all of its text. */
export const lastsPlayed = (e: PlayedEffect) => (e.duration + (e.pieces?.spread ?? 0)) * (e.repeat || 1)

function played(e: SlideEffect, at: number): PlayedEffect[] {
  if (!e.frame || !['entr', 'exit', 'emph', 'path'].includes(e.class)) return []
  const motion = readEffect(e.markup)
  const one = { class: e.class, at: at + e.delayMs, duration: e.durationMs * (motion.reverses ? 2 : 1), repeat: e.repeat, motion, pieces: e.pieces && { by: e.pieces, spread: e.spreadMs ?? 0, backwards: /<p:iterate[^>]*backwards="(1|true)"/.test(e.markup) } }
  if (!e.paragraphs) return [{ ...one, target: e.frame }]
  const [from, to] = e.paragraphs
  return Array.from({ length: Math.min(1000, to - from + 1) }, (_, i) => ({ ...one, target: `${e.frame}/p${from + i}` }))
}

/** The steps of one sequence. */
function stepsOf({ trigger, effects }: AnimationSequence): AnimationStep[] {
  const out: AnimationStep[] = []
  // When what starts together now does, and when all of it has finished.
  let start = 0
  let end = 0
  effects.forEach((e, i) => {
    if (i === 0 || e.start === 'click') {
      out.push({ auto: e.start !== 'click' && !trigger, effects: [], trigger })
      start = end = 0
    } else if (e.start === 'after') start = end
    out[out.length - 1].effects.push(...played(e, start))
    end = Math.max(end, start + e.delayMs + lasts(e))
  })
  return out
}

export function slideSteps(sequences: readonly AnimationSequence[]): SlideSteps {
  if (!sequences.length) return NOTHING
  return { main: sequences.filter((s) => !s.trigger).flatMap(stepsOf), triggered: sequences.filter((s) => s.trigger).flatMap(stepsOf) }
}

/** How long a step takes, from its start to its last effect's end. */
export function stepDuration(step: AnimationStep | undefined): number {
  return Math.max(0, ...(step?.effects ?? []).map((e) => e.at + lastsPlayed(e)))
}

/** The steps that play by themselves when the slide comes up, before the first click. */
export function leadingAutoSteps(steps: readonly AnimationStep[]): number {
  let n = 0
  while (steps[n]?.auto) n++
  return n
}

/** Where going back from `done` steps lands: the click before, or null for the slide before. */
export function stepBack(steps: readonly AnimationStep[], done: number): number | null {
  const start = Math.min(Math.floor(done), steps.length) - 1
  for (let k = start; k >= leadingAutoSteps(steps); k--) if (!steps[k].auto) return k
  return null
}

/** What's hidden before anything plays: what comes in later. */
export function hiddenFirst(steps: readonly AnimationStep[]): Set<string> {
  const hidden = new Set<string>()
  const seen = new Set<string>()
  for (const e of steps.flatMap((s) => s.effects)) {
    if (seen.has(e.target)) continue
    seen.add(e.target)
    if (e.class === 'entr') hidden.add(e.target)
  }
  return hidden
}

/**
 * The frames hidden once `done` steps have played: a frame whose first effect is an entrance
 * is hidden until it plays, and an exit hides its frame.
 */
export function hiddenAfter(steps: readonly AnimationStep[], done: number): Set<string> {
  const hidden = hiddenFirst(steps)
  for (const e of steps.slice(0, done).flatMap((s) => s.effects)) {
    if (e.class === 'entr') hidden.delete(e.target)
    else if (e.class === 'exit') hidden.add(e.target)
  }
  return hidden
}
