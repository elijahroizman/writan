// What animations sound like. One plays at a time, as in PowerPoint: the next one takes its place.

import type { AnimationSound, SlidesEngine } from '../../../engine/slides/engine'
import type { AnimationStep } from './steps'

let playing: { audio: HTMLAudioElement; url: string } | null = null

/** Stops what's heard. */
export function quiet() {
  if (!playing) return
  const { audio, url } = playing
  playing = null
  audio.pause()
  URL.revokeObjectURL(url)
}

function play(engine: SlidesEngine, media: string) {
  quiet()
  const bytes = engine.disposed ? undefined : engine.doc.media(media)
  if (!bytes) return
  const url = URL.createObjectURL(new Blob([bytes as Uint8Array<ArrayBuffer>], { type: 'audio/wav' }))
  const audio = new Audio(url)
  const mine = { audio, url }
  playing = mine
  const over = () => {
    if (playing === mine) quiet()
  }
  audio.onended = over
  // One this system can't play, or that it won't play without a click first.
  audio.play().catch(over)
}

/** Plays the sounds of a step as its effects start. The answer cancels those still to come. */
export function playSounds(engine: SlidesEngine, step: AnimationStep | undefined): () => void {
  const timers = (step?.effects ?? []).flatMap(({ sound, at }) => {
    if (!sound || sound.do === 'none') return []
    return [window.setTimeout(() => (sound.do === 'play' ? play(engine, sound.media) : quiet()), at)]
  })
  return () => timers.forEach((t) => window.clearTimeout(t))
}

/** The sounds a presentation's animations have, each once. */
export function soundsIn(engine: SlidesEngine): Extract<AnimationSound, { do: 'play' }>[] {
  const all = engine.slides.flatMap((s, i) => (s.animated ? engine.animations(i) : [])).flatMap((q) => q.effects.flatMap((e) => (e.sound?.do === 'play' ? [e.sound] : [])))
  return all.filter((s, i) => all.findIndex((o) => o.media === s.media) === i)
}

/** Whether it's a sound PowerPoint takes for an animation: a WAV file. */
export const isWave = (bytes: Uint8Array) => bytes.length > 44 && String.fromCharCode(...bytes.subarray(0, 4), ...bytes.subarray(8, 12)) === 'RIFFWAVE'
