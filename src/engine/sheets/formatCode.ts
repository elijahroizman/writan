// A number format as someone types it, made into one Excel reads. Excel won't open a workbook with one it can't read
// without repairing it, so nothing else goes in a cell. The rules are Microsoft's:
// https://support.microsoft.com/en-us/office/review-guidelines-for-customizing-a-number-format-c0a1d1fa-d3f4-4018-96b7-9c9354dd99f5

/** What can go in brackets: a color, a condition, hours, minutes or seconds in all, a currency or language, and East Asian digits. */
const BRACKETS = /^(black|blue|cyan|green|magenta|red|white|yellow|color ?([1-9]|[1-4]\d|5[0-6])|(<=|>=|<>|<|>|=) ?-?\d+(\.\d+)?|h+|m+|s+|\$[^\]]*|dbnum[1-4])$/i
/** What shows as it is without quotes, besides digits. */
const PLAIN = /[$\-+/():!^&'~{}<>= ]/
/** A year, month, day, hour, minute or second. A `T` between two is ISO 8601's. */
const DATES = /^([ymdhs]+)(?:(t)([ymdhs]+))?$/i
/** Eras, Buddhist years and weekday names, in formats with a date or a language. */
const EASTERN = /^(g{1,3}e{0,2}|e{1,2}|a{3,4}|b{1,4}|r{1,2})$/i

/** The format with words in quotes, as Excel puts them, or why it isn't one. */
export function formatCode(typed: string): { code: string } | { error: string } {
  if (!typed.trim()) return { code: 'General' }
  const parts = typed.match(/"[^"]*"|\[[^\]]*\]|[\\_*][^]|(?<!\p{L})(?:general|am\/pm|a\/p)(?!\p{L})|e[+-](?=[0#?])|\p{L}+|[^]/giu) ?? []
  const sections: string[][] = [[]]
  for (const p of parts) {
    if (p === ';') sections.push([])
    else sections.at(-1)!.push(p)
  }
  if (sections.length > 4) return { error: 'A format has at most four parts between semicolons: for numbers over zero, under zero, zero, and text.' }
  if (parts.filter((p) => /^\[[<>=]/.test(p)).length > 2) return { error: 'A format can have at most two conditions.' }
  let code = ''
  for (const [i, section] of sections.entries()) {
    const has = (what: RegExp) => section.some((p) => what.test(p))
    // Digits after seconds are parts of one.
    const shown = section.map((p) => (/^\[s+\]$/i.test(p) ? 's' : /^["[\\_*]/.test(p) ? ' ' : p)).join('')
    const kinds = { number: /[0#?]/.test(shown.replace(/s\.0+/gi, '')), text: has(/^@$/), general: has(/^general$/i) }
    const dated = has(DATES) || has(/^\[(h+|m+|s+|\$-.*)\]$/i)
    const plain = !kinds.number && !kinds.text && !kinds.general
    if (Object.values(kinds).filter(Boolean).length > 1) return { error: 'A part shows a number, text (@) or General, not two of them.' }
    if (i) code += ';'
    for (const p of section) {
      if (p === '"') return { error: 'A quotation mark has no other to close it.' }
      if (p === '[') return { error: 'A bracket isn’t closed.' }
      if (/^[\\_*]$/.test(p)) return { error: `Put a character after the ${p}.` }
      if (p[0] === '[' && !BRACKETS.test(p.slice(1, -1))) return { error: `Excel has no ${p}. Put words in quotes.` }
      const date = DATES.exec(p)
      if (!plain && !kinds.text && (date || /^(am\/pm|a\/p|\[(h+|m+|s+)\])$/i.test(p))) return { error: `A part can’t have both a number and a date. If “${p}” is a word, put it in quotes.` }
      if (/^\p{L}+$/u.test(p) && !/^general$/i.test(p)) {
        code += date && plain ? (date[2] ? `${date[1]}"${date[2]}"${date[3]}` : p) : dated && plain && EASTERN.test(p) ? p : `"${p}"`
      } else code += /^["[\\_*]|^[a-z]/i.test(p) || /[0-9#?.,%@]/.test(p) || PLAIN.test(p) ? p : `"${p}"`
    }
  }
  // Excel's own limit.
  return code.length > 255 ? { error: 'A format can have at most 255 characters.' } : { code }
}
