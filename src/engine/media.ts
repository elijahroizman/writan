/** The picture a display item shows, if it shows one. */
export const mediaOf = (it: { t: string; media?: string }) => (it.t === 'image' || it.t === 'tile' ? it.media : undefined)

/** The document's picture an id asks for, and how it's recolored, if it is (src/lib/images/recolor.ts). */
export function pictureOf(id: string): { id: string; recolor?: string } {
  const at = id.startsWith('recolor:') ? id.indexOf('|') : -1
  return at < 0 ? { id } : { id: id.slice(at + 1), recolor: id.slice('recolor:'.length, at) }
}
