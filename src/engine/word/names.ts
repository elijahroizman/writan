/** A person's last, first and middle name, from "Baker, Anna Lee" or "Anna Lee Baker". */
export function personNamed(name: string): [last: string, first: string, middle: string] {
  const comma = name.indexOf(',')
  const words = (comma < 0 ? name : name.slice(comma + 1)).trim().split(/\s+/)
  const last = comma < 0 ? words.pop()! : name.slice(0, comma).trim()
  return [last, words[0] ?? '', words.slice(1).join(' ')]
}
