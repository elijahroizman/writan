// The link that opens a shared document in a browser, in Writan's web build (docs/internals/web.md).
// Every release's web build stays at its own address, and the link names the sharer's version, so
// the guest's engine is always the one the sharer's app has.

/** Where the web builds are, on Cloudflare Pages. */
export const WEB_DOMAIN = 'writan.pages.dev'

/**
 * The subdomain of a version's build: `1.0.1` is `v1-0-1`, `1.0.1-nightly.202611300930` is
 * `v1-0-1-n202611300930`. Pages names a branch's address after the branch, cut to 28 characters,
 * hence the short form. scripts/deploy-web.mjs deploys each build under the same name.
 */
export function webAlias(version: string): string {
  return 'v' + version.toLowerCase().replace(/-nightly\./, '-n').replace(/[^a-z0-9]+/g, '-')
}

/** The link to `code` in this version's web build, or in `version`'s. */
export function webLink(code: string, version = __APP_VERSION__): string {
  return `${webBuild(version)}/#${code}`
}

/** Where a version's web build is, if it has one. */
export function webBuild(version: string): string {
  return `https://${webAlias(version)}.${WEB_DOMAIN}`
}
