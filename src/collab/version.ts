// Whether this copy may edit a shared document with the person sharing it. Every copy applies
// everyone's edits with its own engine, so two engines that differ can end up with different
// documents, with no sign of it. So a guest needs the sharer's engine exactly (scripts/engine-id.mjs).
// The invite a code finds says which that is, and one from Writan before it did says nothing.

import { engine } from '../engine/wasm/engine-id.json'
import { fetchBytes, isWeb } from '../lib/platform'
import { displayVersion, isNightlyVersion, newer } from '../lib/versions'
import { getUpdateChannel } from '../state/updateChannel'
import { webBuild, webLink } from './webLink'

/** This copy's engine, and its version for messages and links (`Build` in src-tauri/src/collab/p2p.rs). */
export const BUILD = { engine, version: __APP_VERSION__ }

/** The person sharing has another engine. The message says what to do. */
export class OtherVersion extends Error {
  constructor(
    message: string,
    /** Updating this copy can get their engine. */
    readonly update: boolean,
    /** The document in their version's web build, when there is one. */
    readonly web: string | null,
  ) {
    super(message)
  }
}

/** A release's version, or a nightly's. */
const VERSION = /^\d{1,4}\.\d{1,4}\.\d{1,4}(-nightly\.\d{12})?$/

/** How long to look for a web build before saying there's none. */
const LOOK = 5000

/** Whether `version`'s web build is published and has `engine`. A copy someone built themselves has
 * a version too, but no web build, or a release's with another engine. */
async function hasWebBuild(version: string, engine: string): Promise<boolean> {
  const url = `${webBuild(version)}/engine.json`
  // Pages answers a file that isn't there with the page itself, which isn't JSON.
  const read = async () => (JSON.parse(new TextDecoder().decode(await fetchBytes(url))) as { engine?: unknown }).engine === engine
  return Promise.race([read().catch(() => false), new Promise<false>((r) => setTimeout(() => r(false), LOOK))])
}

/** Throws `OtherVersion` unless the person who shared `code` has this copy's engine. `payload` is their invite's. */
export async function checkVersion(payload: string, code: string): Promise<void> {
  const text = atob(payload.replace(/-/g, '+').replace(/_/g, '/'))
  const invite = JSON.parse(text) as { engine?: unknown; version?: unknown }
  if (invite.engine === BUILD.engine) return
  // Whoever made the invite wrote these, and the version goes in a message and a link.
  const engine = typeof invite.engine === 'string' && /^[0-9a-f]{16}$/.test(invite.engine) ? invite.engine : null
  const version = typeof invite.version === 'string' && VERSION.test(invite.version) ? invite.version : null
  // Only codes from the directory work in a browser; the network's start with 0.
  const internet = !code.startsWith('0')
  if (!engine || !version) {
    throw new OtherVersion(`The person sharing has an older version of Writan, which can’t edit with this one. Ask them to update it${internet ? ', or to send you the browser link from their Share panel' : ''}.`, false, null)
  }
  const web = internet && (await hasWebBuild(version, engine)) ? webLink(code, version) : null
  const newerThere = newer(version, BUILD.version)
  const older = newer(BUILD.version, version)
  const theirs = newerThere ? 'a newer version' : older ? 'an older version' : 'a different build'
  // Updating gets only the channel's own releases: nightlies on nightly, stable ones on stable.
  const update = !isWeb && newerThere && isNightlyVersion(version) === (getUpdateChannel() === 'nightly')
  const ways: string[] = []
  if (update) ways.push('update yours')
  else if (!isWeb && older) ways.push('ask them to update theirs')
  if (web) ways.push(isWeb ? 'open it in their version' : 'open the document in your browser')
  const what = ways.length ? `To edit together, ${ways.join(', or ')}.` : 'You both need the same version to edit together.'
  throw new OtherVersion(`The person sharing has ${theirs} of Writan (${displayVersion(version)}). ${what}`, update, web)
}
