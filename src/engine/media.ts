/** The picture a display item shows, if it shows one. */
export const mediaOf = (it: { t: string; media?: string }) => (it.t === 'image' || it.t === 'tile' ? it.media : undefined)
