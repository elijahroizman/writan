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

/**
 * Zone names only Letter countries use. A browser can report one that its country lists give
 * under an older name: WebKit says America/Indiana/Indianapolis and lists America/Indianapolis.
 */
const LETTER_PREFIXES = ['US/', 'Canada/', 'Mexico/', 'America/Indiana/', 'America/Kentucky/', 'America/North_Dakota/']

/** A zone's name as this browser gives it, so an old name like America/Indianapolis matches. */
function canonicalZone(zone: string): string {
  try {
    return new Intl.DateTimeFormat('en', { timeZone: zone }).resolvedOptions().timeZone ?? zone
  } catch {
    return zone
  }
}

let letterZoneCache: Set<string> | null | undefined

/** The time zones of the Letter countries, or null when this browser can't list a country's zones. */
function letterZones(): Set<string> | null {
  if (letterZoneCache !== undefined) return letterZoneCache
  const zones = new Set<string>()
  for (const country of LETTER) {
    const locale = new Intl.Locale(`und-${country}`) as Intl.Locale & { getTimeZones?: () => string[]; timeZones?: string[] }
    const list = locale.getTimeZones?.() ?? locale.timeZones
    if (!list) return (letterZoneCache = null)
    for (const zone of list) {
      zones.add(zone)
      zones.add(canonicalZone(zone))
    }
  }
  return (letterZoneCache = zones)
}

/** Whether `region`, or else this computer's time zone or languages, is a Letter country. */
export function usesLetter(region: string | null): boolean {
  if (region) return LETTER.has(region.toUpperCase())
  const zone = timeZone()
  const zones = placeless(zone) ? null : letterZones()
  if (zones) return zones.has(zone) || zones.has(canonicalZone(zone)) || LETTER_PREFIXES.some((p) => zone.startsWith(p))
  for (const tag of languages()) {
    const r = tag ? regionOf(tag) : null
    if (r) return LETTER.has(r)
  }
  return false
}

/**
 * Whether a new document starts on US Letter, as Word's do in the US, Canada, Mexico, the
 * Philippines and the other Letter countries. The app goes by the system's region setting (see
 * src-tauri/src/region.rs), read again for each new document so a change applies at once. The
 * web build, or a system that doesn't say, goes by the time zone, then the languages.
 */
export async function letterPaper(): Promise<boolean> {
  const region = isTauri ? await invoke<string | null>('system_region').catch(() => null) : null
  return usesLetter(region)
}
