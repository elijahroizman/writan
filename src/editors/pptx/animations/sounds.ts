// What animations sound like. One plays at a time, as in PowerPoint: the next one takes its place.

import type { SlidesEngine } from '../../../engine/slides/engine'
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
