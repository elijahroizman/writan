// Days as a date control writes them, by Word's date pictures: `d MMMM yyyy`, `dddd, MMMM d, yyyy`.

const names = (lang: string, date: Date, options: Intl.DateTimeFormatOptions, type: 'month' | 'weekday') => {
  const say = (lang: string) => new Intl.DateTimeFormat(lang, { ...options, timeZone: 'UTC' }).formatToParts(date).find((p) => p.type === type)?.value ?? ''
  try {
    return say(lang)
  } catch {
    // Not a language this computer knows, or not one at all.
    return say('en-US')
  }
}

/** `day` (`2026-12-28`) as `format` has it, in `lang`. The time a format asks for is midnight, as Word has it for a picked day. */
export function formatDay(day: string, format: string, lang: string): string {
  const date = new Date(`${day}T00:00:00Z`)
  const [y, m, d] = [date.getUTCFullYear(), date.getUTCMonth() + 1, date.getUTCDate()]
  const two = (n: number) => String(n).padStart(2, '0')
  // With the day beside it, a month is said another way in some languages.
  const month = (month: 'long' | 'short') => names(lang, date, /d/.test(format.replace(/'[^']*'/g, '')) ? { month, day: 'numeric' } : { month }, 'month')
  const parts: Record<string, () => string> = {
    d: () => String(d),
    dd: () => two(d),
    ddd: () => names(lang, date, { weekday: 'short' }, 'weekday'),
    dddd: () => names(lang, date, { weekday: 'long' }, 'weekday'),
    M: () => String(m),
    MM: () => two(m),
    MMM: () => month('short'),
    MMMM: () => month('long'),
    yy: () => two(y % 100),
    yyyy: () => String(y),
    h: () => '12',
    hh: () => '12',
    H: () => '0',
    HH: () => '00',
    m: () => '0',
    mm: () => '00',
    s: () => '0',
    ss: () => '00',
    'am/pm': () => 'AM',
    'AM/PM': () => 'AM',
  }
  return format.replace(/'([^']*)'|am\/pm|d+|M+|y+|h+|H+|m+|s+/gi, (part, quoted?: string) => quoted ?? parts[part]?.() ?? parts[part.slice(0, 4)]?.() ?? part)
}

/** The formats offered, the first for a new control: numbers in the order used where the computer is. */
export function dayFormats(lang: string): string[] {
  const order = new Intl.DateTimeFormat(lang).formatToParts(new Date()).filter((p) => p.type === 'day' || p.type === 'month' || p.type === 'year')
  const [day, month] = ['day', 'month'].map((type) => order.findIndex((p) => p.type === type))
  const numbers = order[0]?.type === 'year' ? 'yyyy/MM/dd' : month < day ? 'M/d/yyyy' : 'dd/MM/yyyy'
  return [numbers, 'yyyy-MM-dd', 'd MMMM yyyy', 'MMMM d, yyyy', 'dddd, d MMMM yyyy', 'dddd, MMMM d, yyyy']
}
