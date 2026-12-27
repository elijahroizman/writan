// Today's date and the time, as Office's date fields show them (`a:fld type="datetime1"`…). A deck's
// date can be one, which PowerPoint keeps up with the calendar whenever it draws it.

const formats = new Map<string, Intl.DateTimeFormat>()

function format(lang: string, options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = `${lang} ${JSON.stringify(options)}`
  let f = formats.get(key)
  if (!f) {
    try {
      f = new Intl.DateTimeFormat(lang || undefined, options)
    } catch {
      // Not a language this computer knows, or not one at all.
      f = new Intl.DateTimeFormat('en-US', options)
    }
    if (formats.size > 64) formats.clear()
    formats.set(key, f)
  }
  return f
}

const SHORT: Intl.DateTimeFormatOptions = { year: 'numeric', month: 'numeric', day: 'numeric' }
const TIME: Intl.DateTimeFormatOptions = { hour: 'numeric', minute: '2-digit' }
const SECONDS: Intl.DateTimeFormatOptions = { ...TIME, second: '2-digit' }
/** 24 hours, whatever the language has. */
const CLOCK: Intl.DateTimeFormatOptions = { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' }

/** The formats PowerPoint offers for a slide's date, in its order, by the field's type. */
export const DATE_FIELDS = Array.from({ length: 13 }, (_, i) => `datetime${i + 1}`)

/** What a field of type `kind` shows in `lang` (`en-US`), or undefined for one Writan doesn't know. */
export function dateField(kind: string, lang: string, now = new Date()): string | undefined {
  const show = (options: Intl.DateTimeFormatOptions, inLang = lang) => format(inLang, options).format(now)
  const part = (options: Intl.DateTimeFormatOptions, type: Intl.DateTimeFormatPartTypes) => format(lang, options).formatToParts(now).find((p) => p.type === type)?.value ?? ''
  const month = part({ month: 'short', day: 'numeric' }, 'month').replace(/\.$/, '')
  const year = String(now.getFullYear() % 100).padStart(2, '0')
  switch (kind) {
    case 'datetime':
    case 'datetimeFigureOut':
    case 'datetime1':
      return show(SHORT)
    case 'datetime2':
      return show({ weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' })
    case 'datetime3':
      // The day first, in English too.
      return show({ year: 'numeric', month: 'long', day: 'numeric' }, /^en\b/i.test(lang) || !lang ? 'en-GB' : lang)
    case 'datetime4':
      return show({ year: 'numeric', month: 'long', day: 'numeric' })
    case 'datetime5':
      return `${now.getDate()}-${month}-${year}`
    case 'datetime6':
      return `${part({ month: 'long', day: 'numeric' }, 'month')} ${year}`
    case 'datetime7':
      return `${month}-${year}`
    case 'datetime8':
      return `${show(SHORT)} ${show(TIME)}`
    case 'datetime9':
      return `${show(SHORT)} ${show(SECONDS)}`
    case 'datetime10':
      return show(CLOCK)
    case 'datetime11':
      return show({ ...CLOCK, second: '2-digit' })
    case 'datetime12':
      return show(TIME)
    case 'datetime13':
      return show(SECONDS)
  }
}
