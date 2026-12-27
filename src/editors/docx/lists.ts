// The ways to number a list that the menu offers, and what a level's number looks like.

import type { LevelDraft, StyleOption } from '../../engine/word/engine'

const INCH = 1440

/** The numbers a level can have, by Word's names, as the dialog lists them. */
export const FORMATS = [
  { value: 'decimal', label: '1, 2, 3' },
  { value: 'decimalZero', label: '01, 02, 03' },
  { value: 'lowerLetter', label: 'a, b, c' },
  { value: 'upperLetter', label: 'A, B, C' },
  { value: 'lowerRoman', label: 'i, ii, iii' },
  { value: 'upperRoman', label: 'I, II, III' },
  { value: 'ordinal', label: '1st, 2nd, 3rd' },
  { value: 'cardinalText', label: 'One, Two, Three' },
  { value: 'ordinalText', label: 'First, Second, Third' },
  { value: 'bullet', label: 'Bullet' },
  { value: 'none', label: 'No number' },
]

const DIGITS: [number, string][] = [
  [100, 'c'],
  [90, 'xc'],
  [50, 'l'],
  [40, 'xl'],
  [10, 'x'],
  [9, 'ix'],
  [5, 'v'],
  [4, 'iv'],
  [1, 'i'],
]

/** A small number in a format, for the dialog's picture of the list. The document's own come from the engine. */
function numeral(n: number, format: string): string {
  const letter = String.fromCharCode(97 + ((n - 1) % 26))
  const roman = () => DIGITS.reduce(({ left, out }, [v, s]) => ({ left: left % v, out: out + s.repeat(Math.floor(left / v)) }), { left: n, out: '' }).out
  const small = n >= 1 && n <= 399
  switch (format) {
    case 'decimalZero':
      return String(n).padStart(2, '0')
    case 'lowerLetter':
      return small ? letter.repeat(Math.ceil(n / 26)) : String(n)
    case 'upperLetter':
      return small ? letter.toUpperCase().repeat(Math.ceil(n / 26)) : String(n)
    case 'lowerRoman':
      return small ? roman() : String(n)
    case 'upperRoman':
      return small ? roman().toUpperCase() : String(n)
    case 'ordinal':
      return `${n}${n % 100 > 10 && n % 100 < 14 ? 'th' : (['th', 'st', 'nd', 'rd'][n % 10] ?? 'th')}`
    case 'cardinalText':
      return ['Zero', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight', 'Nine', 'Ten'][n] ?? String(n)
    case 'ordinalText':
      return ['Zeroth', 'First', 'Second', 'Third', 'Fourth', 'Fifth', 'Sixth', 'Seventh', 'Eighth', 'Ninth', 'Tenth'][n] ?? String(n)
    case 'none':
      return ''
    default:
      return String(n)
  }
}

/** The first label of level `at`. */
export function sample(levels: LevelDraft[], at: number): string {
  const { text = '', format = 'decimal', legal } = levels[at]
  if (format === 'bullet') return text
  return text.replace(/%([1-9])/g, (_, d: string) => {
    const l = levels[Number(d) - 1]
    if (!l || Number(d) - 1 > at) return ''
    return numeral(l.start ?? 1, legal && l.format !== 'decimalZero' ? 'decimal' : (l.format ?? 'decimal'))
  })
}

/** A label in its parts: what's before its numbers, the numbers, and what's after. */
export function parts(text: string): { before: string; numbers: string; after: string } {
  // Only text: there's no number for some of it to come after.
  if (!/%[1-9]/.test(text)) return { before: text, numbers: '', after: '' }
  const [, before = '', numbers = '', after = ''] = /^(.*?)((?:%[1-9].*)?%[1-9])?((?:(?!%[1-9]).)*)$/s.exec(text) ?? []
  return { before, numbers, after }
}

/** `%1.%2.%3` for the third level. */
export const above = (at: number) => Array.from({ length: at + 1 }, (_, i) => `%${i + 1}`).join('.')

const levels = (level: (at: number) => LevelDraft): LevelDraft[] =>
  Array.from({ length: 9 }, (_, at) => ({ start: 1, align: 'left', after: 'tab', legal: false, restart: true, ...level(at) }))
/** Each level a quarter inch in from the one above. */
const stepped = (at: number) => ({ numberAt: (INCH / 4) * at, textAt: (INCH / 4) * (at + 1) })
const LETTERED = ['decimal', 'lowerLetter', 'lowerRoman']

/** Word's own multilevel lists. */
export const PRESETS: { label: string; levels: LevelDraft[] }[] = [
  { label: '1.  a.  i.', levels: levels((at) => ({ format: LETTERED[at % 3], text: `%${at + 1}.`, ...stepped(at) })) },
  { label: '1)  a)  i)', levels: levels((at) => ({ format: LETTERED[at % 3], text: at < 3 ? `%${at + 1})` : at < 6 ? `(%${at + 1})` : `%${at + 1}.`, ...stepped(at) })) },
  {
    label: '1.  1.1.  1.1.1.',
    levels: levels((at) => ({ format: 'decimal', text: `${above(at)}.`, numberAt: stepped(at).numberAt, textAt: [360, 792, 1224, 1728, 2232, 2736, 3240, 3744, 4320][at] })),
  },
  {
    label: 'I.  A.  1.  a)',
    levels: levels((at) => ({
      format: ['upperRoman', 'upperLetter', 'decimal', 'lowerLetter', 'decimal', 'lowerLetter', 'lowerRoman', 'lowerLetter', 'lowerRoman'][at],
      text: at < 3 ? `%${at + 1}.` : at === 3 ? '%4)' : `(%${at + 1})`,
      numberAt: (INCH / 2) * at,
      textAt: (INCH / 2) * at + 432,
    })),
  },
  {
    label: 'Article I.  Section 1.01  (a)',
    levels: levels((at) => ({
      format: ['upperRoman', 'decimalZero', 'lowerLetter', 'lowerRoman', 'decimal', 'lowerLetter', 'lowerRoman', 'lowerLetter', 'lowerRoman'][at],
      text: ['Article %1.', 'Section %1.%2', '(%3)', '(%4)', '%5)', '%6)', '%7)', '%8.', '%9.'][at],
      legal: at === 1,
      after: at < 2 ? 'space' : 'tab',
      numberAt: at < 2 ? 0 : 288 + 144 * (at - 2),
      textAt: at < 2 ? 0 : 720 + 144 * (at - 2),
    })),
  },
]

/** 1, 1.1, 1.1.1 for the headings, by the styles' ids in this document. */
export function headings(styles: StyleOption[]): LevelDraft[] {
  return levels((at) => ({
    format: 'decimal',
    text: above(at),
    numberAt: 0,
    textAt: 432 + 144 * at,
    style: styles.find((s) => s.name.toLowerCase() === `heading ${at + 1}`)?.styleId ?? (at < 6 ? `Heading${at + 1}` : ''),
  }))
}
