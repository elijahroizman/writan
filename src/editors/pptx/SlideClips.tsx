import type { Element, SlidesEngine } from '../../engine/slides/engine'
import { ClipPlayer } from './ClipPlayer'

/** The videos and sounds of the slide shown, once they've started: whether each plays now, by its frame. */
export type ClipsPlaying = Record<string, boolean>

/** Every frame with a video or sound, those in groups too. */
export const clipsIn = (elements: readonly Element[]): Element[] => elements.flatMap((el) => (el.clip ? [el] : clipsIn(el.children ?? [])))

/** Plays a slide's videos over their posters, and its sounds. */
export function SlideClips({ engine, elements, playing, scale, onPlaying }: { engine: SlidesEngine; elements: readonly Element[]; playing: ClipsPlaying; scale: number; onPlaying: (id: string, playing: boolean) => void }) {
  return clipsIn(elements)
    .filter((el) => el.id in playing)
    .map((el) => {
      const player = <ClipPlayer key={el.id} engine={engine} clip={el.clip!} playing={playing[el.id]} onPlaying={(now) => onPlaying(el.id, now)} />
      if (!el.clip!.video) return player
      const flip = `scale(${el.flipHorizontal ? -1 : 1}, ${el.flipVertical ? -1 : 1})`
      return (
        <div key={el.id} className="present-clip" style={{ left: el.x * scale, top: el.y * scale, width: el.width * scale, height: el.height * scale, rotate: `${el.rotation}deg`, transform: flip }}>
          {player}
        </div>
      )
    })
}
