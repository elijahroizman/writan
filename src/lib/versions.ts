// Version order and display. Releases are SemVer: 0.19.0, 1.0.0. A nightly is the next minor
// release with a pre-release part holding its UTC build time, 1.1.0-nightly.202611280930 after
// 1.0.0 or a 1.0.1 hotfix, so it sorts after the stable release it follows and before the next
// minor one (docs/internals/releasing.md). Its tag and title use the same date and time
// (scripts/nightly.mjs): v1.1.0-nightly-2026-11-28-0930 and "Writan Nightly v1.1.0 2026-11-28 09:30 UTC".

const DIGITS = /^\d+$/

function cmpDigits(a: string, b: string): number {
  const da = a.replace(/^0+/, '')
  const db = b.replace(/^0+/, '')
  if (da.length !== db.length) return da.length > db.length ? 1 : -1
  if (da !== db) return da > db ? 1 : -1
  return 0
}

/** Orders text by code point, as the app's Rust side does (`<` on strings would put 😀 before ﬀ). */
function cmpCodePoints(a: string, b: string): number {
  const ia = a[Symbol.iterator]()
  const ib = b[Symbol.iterator]()
  for (;;) {
    const x = ia.next()
    const y = ib.next()
    if (x.done || y.done) return x.done && y.done ? 0 : x.done ? -1 : 1
    const d = x.value.codePointAt(0)! - y.value.codePointAt(0)!
    if (d) return d > 0 ? 1 : -1
  }
}

/** Orders versions the way SemVer does: negative, zero or positive as `a` is older, equal or newer. */
export function compareVersions(a: string, b: string): number {
  const split = (v: string) => {
    const core = v.split('+')[0]
    const dash = core.indexOf('-')
    const release = (dash < 0 ? core : core.slice(0, dash)).split('.').map((n) => (DIGITS.test(n) ? n : '0'))
    return { release, pre: dash < 0 ? null : core.slice(dash + 1).split('.') }
  }
  const pa = split(a)
  const pb = split(b)
  for (let i = 0; i < Math.max(pa.release.length, pb.release.length); i++) {
    const cmp = cmpDigits(pa.release[i] ?? '0', pb.release[i] ?? '0')
    if (cmp !== 0) return cmp
  }
  // A pre-release comes before its release.
  if (!pa.pre || !pb.pre) return pa.pre ? -1 : pb.pre ? 1 : 0
  for (let i = 0; i < Math.max(pa.pre.length, pb.pre.length); i++) {
    const x = pa.pre[i]
    const y = pb.pre[i]
    if (x === undefined) return -1
    if (y === undefined) return 1
    const nx = DIGITS.test(x)
    const ny = DIGITS.test(y)
    if (nx && ny) {
      const cmp = cmpDigits(x, y)
      if (cmp !== 0) return cmp
    } else if (nx !== ny) {
      // Numeric identifiers sort before alphanumeric ones.
      return nx ? -1 : 1
    } else if (x !== y) {
      return cmpCodePoints(x, y)
    }
  }
  return 0
}

/** Whether version `a` is newer than `b`. */
export function newer(a: string, b: string): boolean {
  return compareVersions(a, b) > 0
}

const NIGHTLY = /^(\d+\.\d+\.\d+)-nightly\.(\d{4})(\d{2})(\d{2})(\d{2})(\d{2})$/
const NIGHTLY_TAG = /^v(\d+\.\d+\.\d+)-nightly-(\d{4})-(\d{2})-(\d{2})-(\d{2})(\d{2})$/

/**
 * The version a release tag stands for: v1.0.0 is 1.0.0, and a nightly's
 * v1.1.0-nightly-2026-11-28-0930 is 1.1.0-nightly.202611280930. Nightlies before that were tagged
 * v<version>, which reads the same way. A tag that isn't a version comes back as it is.
 */
export function versionFromTag(tag: string): string {
  const m = NIGHTLY_TAG.exec(tag)
  if (m) return `${m[1]}-nightly.${m.slice(2).join('')}`
  return /^v\d/.test(tag) ? tag.slice(1) : tag
}

/** The release tag for `version`, which `versionFromTag` turns back: v1.0.0, or a nightly's v1.1.0-nightly-2026-11-28-0930. */
export function tagFromVersion(version: string): string {
  const m = NIGHTLY.exec(version)
  if (!m || !nightlyDate(version)) return `v${version}`
  const [, base, y, mo, d, h, mi] = m
  return `v${base}-nightly-${y}-${mo}-${d}-${h}${mi}`
}

/** When a nightly was built, or null for any other version. */
export function nightlyDate(version: string): Date | null {
  const m = NIGHTLY.exec(version)
  if (!m) return null
  const [y, mo, d, h, mi] = m.slice(2).map(Number)
  const date = new Date(Date.UTC(y, mo - 1, d, h, mi))
  // Date.UTC rolls month 13 over into the next year; a stamp like that isn't a nightly.
  return date.getUTCMonth() === mo - 1 && date.getUTCDate() === d && h < 24 && mi < 60 ? date : null
}

export const isNightlyVersion = (version: string) => nightlyDate(version) !== null

/**
 * A version for people to read: 0.19.0 as it is, a nightly as "Nightly v1.1.0 2026-11-28 09:30 UTC",
 * in UTC so it matches the nightly's release title on GitHub.
 */
export function displayVersion(version: string): string {
  const m = NIGHTLY.exec(version)
  if (!m || !nightlyDate(version)) return version
  const [, base, y, mo, d, h, mi] = m
  return `Nightly v${base} ${y}-${mo}-${d} ${h}:${mi} UTC`
}
