// Changes in a welcome, as the text the relay sent. JavaScript's numbers can't hold all of the
// engine's: -0 comes back out as 0 and a whole number past 2^53 as another one. A copy that joins later
// would then have other content than the rest, and leave out the next change to it.

/** The end of the JSON value that starts at `at`: past its last character. */
function endOf(text: string, at: number): number {
  let depth = 0
  for (let i = at; i < text.length; i++) {
    const c = text[i]
    if (c === '"') {
      for (i++; text[i] !== '"'; i++) if (text[i] === '\\') i++
      if (!depth) return i + 1
    } else if (c === '{' || c === '[') depth++
    else if (c === '}' || c === ']') {
      // The end of what a bare number or word is in.
      if (!depth) return i
      if (!--depth) return i + 1
    } else if (c === ',' && !depth) return i
  }
  return text.length
}

/** The items of the array `key` of the object `text` is, each as its own text. `text` is JSON without
 * spaces between its parts, as the relay writes it. */
export function rawItems(text: string, key: string): string[] {
  const items: string[] = []
  for (let at = 1; at < text.length && text[at] !== '}'; ) {
    const colon = endOf(text, at)
    const value = colon + 1
    if (text.slice(at, colon) === JSON.stringify(key)) {
      for (let i = value + 1; text[i] !== ']' && i < text.length; ) {
        const end = endOf(text, i)
        items.push(text.slice(i, end))
        i = text[end] === ',' ? end + 1 : end
      }
      return items
    }
    const end = endOf(text, value)
    at = text[end] === ',' ? end + 1 : end
  }
  return items
}
