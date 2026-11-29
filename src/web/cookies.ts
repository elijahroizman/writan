// What the web build remembers about the person: their name and their analytics choice, so the
// onboarding asks once. Kept in cookies, not localStorage, because each Writan version is served
// from its own subdomain (v1-0-1-nightly-….writan.pages.dev) and localStorage is per origin.
// A cookie for the parent domain reaches them all.

/** The domain every version of the web build is served under. */
const BASE = 'writan.pages.dev'
const YEAR_S = 365 * 24 * 60 * 60

export const NAME_COOKIE = 'writan_name'
/** `1` or `0`; missing until the person decides. */
export const ANALYTICS_COOKIE = 'writan_analytics'
export const ANALYTICS_ID_COOKIE = 'writan_aid'

function attributes(): string {
  if (typeof location === 'undefined') return ''
  const host = location.hostname
  const domain = host === BASE || host.endsWith(`.${BASE}`) ? `; Domain=${BASE}` : ''
  const secure = location.protocol === 'https:' ? '; Secure' : ''
  return `; Path=/${domain}; SameSite=Lax${secure}`
}

export function getCookie(name: string): string | null {
  if (typeof document === 'undefined') return null
  for (const part of document.cookie.split(';')) {
    const eq = part.indexOf('=')
    if (eq < 0) continue
    if (part.slice(0, eq).trim() !== name) continue
    try {
      return decodeURIComponent(part.slice(eq + 1).trim())
    } catch {
      return null
    }
  }
  return null
}

export function setCookie(name: string, value: string): void {
  if (typeof document === 'undefined') return
  document.cookie = `${name}=${encodeURIComponent(value)}; Max-Age=${YEAR_S}${attributes()}`
}

export function deleteCookie(name: string): void {
  if (typeof document === 'undefined') return
  document.cookie = `${name}=; Max-Age=0${attributes()}`
}
