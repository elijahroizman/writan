// Where the computer is, worked out on it with nothing looked up. Usage data's default
// (state/analytics.ts) and a new Word document's paper go by it.

import { invoke } from '@tauri-apps/api/core'
import { isTauri } from './platform'

/** The region of a language tag, such as `GB` from `en-GB`, or null when it names none. */
export function regionOf(tag: string): string | null {
  try {
    const region = new Intl.Locale(tag).region
    if (region) return region.toUpperCase()
  } catch {
    // Not a valid tag: fall back to reading it.
  }
  const match = /^[a-z]{2,3}(?:[-_][a-z]{4})?[-_]([a-z]{2})\b/i.exec(tag)
  return match ? match[1].toUpperCase() : null
}

/** Zones that say nothing about where the computer is. */
export const placeless = (zone: string) => !zone || zone === 'UTC' || zone === 'GMT' || zone.startsWith('Etc/') || zone === 'Universal' || zone === 'Zulu'

/** The computer's time zone, or '' when it has none. */
export function timeZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone ?? ''
  } catch {
    return ''
  }
}

/** The browser's languages, most preferred first. */
export const languages = (): readonly string[] =>
  typeof navigator === 'undefined' ? [] : navigator.languages?.length ? navigator.languages : [navigator.language]

/** Where US Letter is the usual paper, from Unicode CLDR's paper size data. A4 is usual elsewhere. */
const LETTER = new Set(['US', 'CA', 'MX', 'PH', 'BZ', 'CL', 'CO', 'CR', 'GT', 'NI', 'PA', 'PR', 'SV', 'VE'])

/** The time zones of the Letter countries, or null when this browser can't list a country's zones. */
function letterZones(): Set<string> | null {
  const zones = new Set<string>()
  for (const country of LETTER) {
    const locale = new Intl.Locale(`und-${country}`) as Intl.Locale & { getTimeZones?: () => string[]; timeZones?: string[] }
    const list = locale.getTimeZones?.() ?? locale.timeZones
    if (!list) return null
    for (const zone of list) zones.add(zone)
  }
  return zones
}

/** Whether `region`, or else this computer's time zone or languages, is a Letter country. */
export function usesLetter(region: string | null): boolean {
  if (region) return LETTER.has(region.toUpperCase())
  const zone = timeZone()
  const zones = placeless(zone) ? null : letterZones()
  if (zones) return zones.has(zone) || zone.startsWith('US/') || zone.startsWith('Canada/')
  for (const tag of languages()) {
    const r = tag ? regionOf(tag) : null
    if (r) return LETTER.has(r)
  }
  return false
}

let letter: Promise<boolean> | null = null

/**
 * Whether new documents start on US Letter, as Word's do in the US, Canada, Mexico, the
 * Philippines and the other Letter countries. The app goes by the system's region setting (see
 * src-tauri/src/region.rs). The web build, or a system that doesn't say, goes by the time zone,
 * then the languages.
 */
export function letterPaper(): Promise<boolean> {
  letter ??= (isTauri ? invoke<string | null>('system_region').catch(() => null) : Promise.resolve(null)).then(usesLetter)
  return letter
}
