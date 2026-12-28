// What each click of a slideshow plays: a slide's animations (engine.animations) put on a timeline.

import type { AnimationSequence, AnimationSound, SlideEffect } from '../../../engine/slides/engine'
import { readEffect, type Motion } from './markup'

/** An effect in a step. */
export interface PlayedEffect {
  /** What it's on: a frame (`"7"`), one paragraph of its text (`"7/p1"`) or one part of a chart (`"7/s0"`). */
  target: string
  class: string
  /** When it starts, from when its step does, and how long it takes, in milliseconds. */
  at: number
  duration: number
  /** How many times it plays, 0 for until the next click. */
  repeat: number
  motion: Motion
  sound?: AnimationSound
  /** Its text's words or letters play one after another, from the first to the last in `spread` milliseconds more. */
  pieces?: { by: 'words' | 'letters'; spread: number; backwards: boolean }
}

/** What a step does to a video or sound on the slide, `at` milliseconds after it starts. */
export interface ClipCommand {
  frame: string
  does: 'play' | 'toggle' | 'stop'
  at: number
}

/** What one click plays; `auto` steps play by themselves after the one before. */
export interface AnimationStep {
  auto: boolean
  effects: PlayedEffect[]
  clips?: ClipCommand[]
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
  const sound = e.sound
  if (!e.paragraphs) return [{ ...one, sound, target: e.part ? `${e.frame}/${e.part}` : e.frame }]
  const [from, to] = e.paragraphs
  return Array.from({ length: Math.min(1000, to - from + 1) }, (_, i) => ({ ...one, sound: i ? undefined : sound, target: `${e.frame}/p${from + i}` }))
}

const NS = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'
const at = (attribute: string) => `<p:cBhvr><p:cTn dur="1" fill="hold"/><p:attrNameLst><p:attrName>${attribute}</p:attrName></p:attrNameLst></p:cBhvr>`
const dims = (color: string) => `<p:cTn ${NS} fill="hold"><p:childTnLst><p:animClr clrSpc="rgb" dir="cw">${at('ppt_c')}<p:to><a:${/^[0-9a-f]{6}$/i.test(color) ? 'srgbClr' : 'schemeClr'} val="${color}"/></p:to></p:animClr></p:childTnLst></p:cTn>`

/** Hides a shape at `at`. */
export const hiding = (target: string, at: number): PlayedEffect => {
  const time = { delay: 0, duration: 1, accelerate: 0, decelerate: 0, reverses: false, repeat: 1, holds: true, warp: null }
  return { target, class: 'exit', at, duration: 1, repeat: 1, motion: { ...time, behaviors: [{ ...time, does: 'set', attribute: 'style.visibility', to: 'hidden' }] } }
}

/** What becomes of what an effect was on, as an effect of its own that takes a moment. */
function follows(e: SlideEffect, all: PlayedEffect[]): { now: PlayedEffect[]; next: PlayedEffect[] } {
  const after = e.after
  if (!after || after.do === 'none') return { now: [], next: [] }
  // One that repeats until the next click ends with that.
  if (after.do === 'hide' && e.repeat) return { now: all.map((p) => hiding(p.target, p.at + lastsPlayed(p))), next: [] }
  if (after.do !== 'dim') return { now: [], next: all.map((p) => hiding(p.target, 0)) }
  const motion = readEffect(dims(after.color))
  return { now: [], next: all.map((p) => ({ target: p.target, class: 'emph', at: 0, duration: 1, repeat: 1, motion })) }
}

function commandOf(e: SlideEffect): ClipCommand['does'] | null {
  const cmd = e.class === 'mediacall' && /<p:cmd\b[^>]*\bcmd="(\w+)/.exec(e.markup)?.[1]
  return cmd ? (cmd.startsWith('play') ? 'play' : cmd === 'togglePause' ? 'toggle' : 'stop') : null
}

/** The steps of one sequence. */
function stepsOf({ trigger, effects }: AnimationSequence): AnimationStep[] {
  const out: AnimationStep[] = []
  // When what starts together now does, and when all of it has finished.
  let start = 0
  let end = 0
  // What the next click does to what came before.
  let next: PlayedEffect[] = []
  effects.forEach((e, i) => {
    if (i === 0 || e.start === 'click') {
      out.push({ auto: e.start !== 'click' && !trigger, effects: next, trigger })
      next = []
      start = end = 0
    } else if (e.start === 'after') start = end
    const all = played(e, start)
    const after = follows(e, all)
    out[out.length - 1].effects.push(...all, ...after.now)
    const does = commandOf(e)
    if (does && e.frame) (out[out.length - 1].clips ??= []).push({ frame: e.frame, does, at: start + e.delayMs })
    next.push(...after.next)
    end = Math.max(end, start + e.delayMs + lasts(e))
  })
  return out
}

export function slideSteps(sequences: readonly AnimationSequence[]): SlideSteps {
  if (!sequences.length) return NOTHING
  // A click on a video or sound always plays or pauses it, whether or not the file says so.
  sequences = sequences.filter((s) => !s.trigger || !s.effects.every((e) => e.frame === s.trigger && commandOf(e)))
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
