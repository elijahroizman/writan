// How a statement reads for every value of its cell. Haiku writes these (src-tauri/src/living), and
// they're saved in the document, so nothing in one is trusted until validPhrasing has seen it.
export interface Phrasing { threshold: number; above: string; one: string; equal: string; below: string }

const small = 'zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen'.split(' ')
const tens = 'zero ten twenty thirty forty fifty sixty seventy eighty ninety'.split(' ')

function words(n: number): string {
  if (!Number.isInteger(n) || n < 0 || n >= 100) return plain(n)
  if (n < 20) return small[n]
  return tens[Math.floor(n / 10)] + (n % 10 ? '-' + small[n % 10] : '')
}

// Without the noise of binary fractions: 0.1 + 0.2 is 0.3.
const plain = (n: number) => String(Number(n.toPrecision(12)))
const scales: Record<string, number> = { '%': 100, k: 1e-3, m: 1e-6, b: 1e-9 }

const token = /\{(?:(s|words|Words)|(amount|value)(?::(,?)(?:\.(\d))?([%kmb]?))?)\}/g
const templates = (r: Phrasing) => [r.above, r.one, r.equal, r.below]

export function validPhrasing(input: unknown): input is Phrasing {
  if (!input || typeof input !== 'object') return false
  const r = input as Phrasing
  // No braces but the tokens', and nothing that would break the paragraph up.
  const valid = (s: unknown) => typeof s === 'string' && !!s.trim() && s.length <= 500 && !/[{}\x00-\x1f\ufffc]/.test(s.replace(token, ''))
  return Number.isFinite(r.threshold) && templates(r).every(valid)
}

export function phrase(rule: Phrasing, value: number): string {
  const delta = Number((value - rule.threshold).toPrecision(12))
  const template = delta < 0 ? rule.below : delta === 0 ? rule.equal : delta === 1 ? rule.one : rule.above
  const amount = Math.abs(delta)
  return template.replace(token, (_, word, name, comma, digits, scale) => {
    if (word === 's') return amount === 1 ? '' : 's'
    if (word) {
      const text = words(amount)
      return word === 'Words' ? text[0].toUpperCase() + text.slice(1) : text
    }
    const n = (name === 'value' ? value : amount) * (scales[scale] ?? 1)
    if (!comma && digits === undefined) return plain(n)
    const places = digits === undefined ? { maximumFractionDigits: 10 } : { minimumFractionDigits: Number(digits), maximumFractionDigits: Number(digits) }
    return Number(n.toPrecision(12)).toLocaleString('en-US', { useGrouping: !!comma, ...places })
  })
}

export function cellPosition(address: string): [number, number] | null {
  const match = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(address)
  if (!match) return null
  const row = Number(match[2])
  const col = [...match[1]].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0)
  return col <= 16384 && row <= 1048576 ? [row - 1, col - 1] : null
}
