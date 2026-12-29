// Slides copied in the slide list, on their way to this presentation or another one. They're bytes: a small
// presentation of only those slides (crates/office-slides/src/view/copied.rs).

import { base64ToBytes, bytesToBase64 } from '../../lib/base64'
import type { Element, SlidesEngine } from './engine'

/** What copied slides are on the clipboard as. */
const SLIDE_CLIPBOARD = 'application/x-writan-slides'
/** The most that goes on the clipboard itself, which is text. More (a video, say) is only named there, and kept here
 * while the presentation it's from is open. */
const MOST = 16 << 20
const NAMED = 'kept:'

/** The last slides copied here, also for a paste from a menu, which can't read the clipboard's own types. */
let kept: { from: SlidesEngine | null; id: string; bytes: Uint8Array } | null = null
/** Keeps slides that were cut, however much they are and whatever closes: they're nowhere else. */
export const keepCut = () => {
  if (kept) kept.from = null
}

// Whatever else is copied here takes their place. The slide list's own copies come after, and set it again.
for (const type of ['copy', 'cut']) window.addEventListener(type, () => (kept = null), true)

/** Puts slides on the clipboard, with their text for other apps. Returns whether it could. */
export function copySlides(engine: SlidesEngine, indexes: readonly number[], data: DataTransfer): boolean {
  const bytes = engine.doc.copySlides(Uint32Array.from(indexes))
  if (!bytes) return false
  kept = { from: engine, id: crypto.randomUUID(), bytes }
  data.setData(SLIDE_CLIPBOARD, bytes.length > MOST ? NAMED + kept.id : bytesToBase64(bytes))
  const text = (index: number) => (JSON.parse(engine.doc.elements(index)) as Element[]).map((e) => e.text).filter(Boolean).join('\n')
  data.setData('text/plain', indexes.map(text).join('\n\n'))
  return true
}

/** `copySlides` from a menu, where no key was pressed for the browser to ask the page what to copy. */
export function copySlidesFromMenu(engine: SlidesEngine, indexes: readonly number[]): boolean {
  // Someone may have deleted them while the menu was open. What was copied before stays then.
  if (!indexes.length) return false
  let copied = false
  // It only copies with something selected on the page, or when the page says there is something.
  const allow = (e: Event) => e.preventDefault()
  const copy = (e: ClipboardEvent) => {
    e.preventDefault()
    e.stopImmediatePropagation()
    copied = copySlides(engine, indexes, e.clipboardData!)
  }
  document.addEventListener('beforecopy', allow, true)
  document.addEventListener('copy', copy, true)
  document.execCommand('copy')
  document.removeEventListener('beforecopy', allow, true)
  document.removeEventListener('copy', copy, true)
  return copied
}

/** The slides a paste has: null for none, `gone` when they were only kept here and aren't any more. */
export function slidesIn(data: DataTransfer | null): Uint8Array | 'gone' | null {
  const said = data?.getData(SLIDE_CLIPBOARD)
  if (!said) return null
  if (!said.startsWith(NAMED)) return base64ToBytes(said)
  return kept && said === NAMED + kept.id ? kept.bytes : 'gone'
}

/** The last slides copied here, if nothing else was since. */
export const keptSlides = () => kept?.bytes ?? null

/** Lets go of what a presentation that closes had copied, when it's a lot. Slides that were cut stay. */
export function letGoOfSlides(engine: SlidesEngine) {
  if (kept?.from !== engine) return
  kept = kept.bytes.length > MOST ? null : { ...kept, from: null }
}
