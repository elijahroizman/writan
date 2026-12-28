import { useEffect, useRef, useState } from 'react'
import type { SlideClip, SlidesEngine } from '../../engine/slides/engine'
import { clipUrl } from './clips'

/** A presentation's own video or sound playing, without what's trimmed off it. It loops and is muted as the file says. */
export function ClipPlayer({ engine, clip, playing, controls, onPlaying }: {
  engine: SlidesEngine
  clip: SlideClip
  playing: boolean
  controls?: boolean
  /** It stopped at its end, or couldn't start. */
  onPlaying?: (playing: boolean) => void
}) {
  const ref = useRef<HTMLVideoElement>(null)
  const [url, setUrl] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const shown = useRef<HTMLVideoElement>(null)
  const { media, loops, muted } = clip
  const [from, cut] = clip.trim ?? [0, 0]
  const told = useRef(onPlaying)
  told.current = onPlaying
  useEffect(() => {
    // Whoever waits for its end doesn't have to.
    if (failed && playing) told.current?.(false)
  }, [failed, playing])
  useEffect(() => {
    const made = clipUrl(engine, { media } as SlideClip)
    setUrl(made)
    setFailed(!made)
    return () => {
      // Or WebKit holds on to what it decoded until the element is collected.
      shown.current?.removeAttribute('src')
      shown.current?.load()
      if (made) URL.revokeObjectURL(made)
    }
  }, [engine, media])
  const end = () => {
    const el = ref.current!
    return el.duration - cut / 1000
  }
  useEffect(() => {
    const el = ref.current
    if (!el || !url) return
    shown.current = el
    if (!playing) return el.pause()
    if (el.ended || (Number.isFinite(el.duration) && el.currentTime >= end() - 0.05)) el.currentTime = from / 1000
    // Stopped by going on before it started, which isn't a failure.
    el.play().catch((e: Error) => {
      if (e.name === 'AbortError') return
      if (e.name !== 'NotAllowedError') setFailed(true)
      told.current?.(false)
    })
  }, [playing, url])
  const Tag = clip.video ? 'video' : 'audio'
  if (failed) return clip.video || controls ? <p className="clip-failed">This computer can’t play this {clip.video ? 'video' : 'sound'}.</p> : null
  if (!url) return null
  return (
    <Tag
      ref={ref}
      className="clip-player"
      src={url}
      loop={loops && !cut && !from}
      muted={muted}
      controls={controls}
      playsInline
      onLoadedMetadata={(e) => from && (e.currentTarget.currentTime = from / 1000)}
      onTimeUpdate={(e) => {
        const el = e.currentTarget
        if (!(cut || from) || el.paused || !Number.isFinite(el.duration) || el.currentTime < end()) return
        if (loops) el.currentTime = from / 1000
        else {
          el.pause()
          onPlaying?.(false)
        }
      }}
      onEnded={(e) => {
        if (!loops) return onPlaying?.(false)
        e.currentTarget.currentTime = from / 1000
        void e.currentTarget.play()
      }}
      onError={() => setFailed(true)}
    />
  )
}
