#!/usr/bin/env node
// Checks the TeX installer downloads Writan offers. The URLs come out of tex.rs rather than
// being pinned a second time here, so an app update can't move one without the other.

import { readFileSync } from 'node:fs'
import net from 'node:net'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

// Node gives a connection family 250ms before trying the next one. On IPv4-only networks an
// immediate IPv6 failure can end the first attempt before IPv4's slower connect finishes, so
// give each family five seconds. The process only makes these few HTTPS requests.
net.setDefaultAutoSelectFamilyAttemptTimeout(5000)

const REPO_ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)))
const ATTEMPTS = 5
const TIMEOUT_MS = 20_000

function captureOne(source, pattern, what) {
  const matches = [...source.matchAll(pattern)]
  if (matches.length !== 1) {
    throw new Error(`desktop/services/src/tex.rs has ${matches.length} matches for ${what}; expected exactly one.`)
  }
  return matches[0][1]
}

export function extractTexInstallerUrls(source) {
  const miktexName = captureOne(
    source,
    /const MIKTEX: \(&str, &str\) = \(\s*"([^"]+)"/g,
    'the pinned MiKTeX installer name',
  )
  const miktexTemplate = captureOne(
    source,
    /let url = format!\("(https:[^"]*\{name\}[^"]*)"\)/g,
    'the MiKTeX download URL',
  )
  const mactexName = captureOne(
    source,
    /_\s*=>\s*"(MacTeX\.pkg)"/g,
    'the MacTeX installer name',
  )
  const basictexName = captureOne(
    source,
    /"basictex"\s*=>\s*"(BasicTeX\.pkg)"/g,
    'the BasicTeX installer name',
  )
  const mactexTemplate = captureOne(
    source,
    /&format!\("(https:[^"]*\{name\}[^"]*)"\)/g,
    'the MacTeX download URL',
  )
  return [
    { id: 'miktex', label: 'MiKTeX installer', url: miktexTemplate.replaceAll('{name}', miktexName) },
    { id: 'mactex', label: 'MacTeX installer', url: mactexTemplate.replaceAll('{name}', mactexName) },
    { id: 'basictex', label: 'BasicTeX installer', url: mactexTemplate.replaceAll('{name}', basictexName) },
  ]
}

export function readTexInstallerUrls(root = REPO_ROOT) {
  return extractTexInstallerUrls(readFileSync(join(root, 'desktop/services/src/tex.rs'), 'utf8'))
}

const sleep = (ms) => new Promise((resolveSleep) => setTimeout(resolveSleep, ms))

function errorText(error) {
  if (!(error instanceof Error)) return String(error)
  const cause = error.cause
  if (cause?.errors?.length) {
    return `${error.message}: ${cause.errors.map((item) => item.message).join('; ')}`
  }
  if (cause instanceof Error) return `${error.message}: ${cause.message}`
  return error.message
}

// A GET with the app's user agent, as tex.rs downloads: some mirrors answer HEAD differently.
// Only the status matters, so the body is cancelled once the headers arrive.
async function getOnce(url) {
  try {
    const response = await fetch(url, {
      redirect: 'follow',
      signal: AbortSignal.timeout(TIMEOUT_MS),
      headers: { 'user-agent': 'Writan' },
    })
    await response.body?.cancel().catch(() => {})
    if (response.status >= 200 && response.status < 300) {
      return { ok: true, status: response.status, finalUrl: response.url }
    }
    return { ok: false, error: `${response.status} ${response.statusText}`.trim() }
  } catch (error) {
    return { ok: false, error: errorText(error) }
  }
}

async function checkUrl({ label, url }) {
  let lastError = 'no response'
  for (let attempt = 1; attempt <= ATTEMPTS; attempt++) {
    const result = await getOnce(url)
    if (result.ok) {
      return { ok: true, attempt, status: result.status, finalUrl: result.finalUrl }
    }
    lastError = result.error
    if (attempt < ATTEMPTS) {
      console.error(`${label}: attempt ${attempt} failed (${lastError}); retrying`)
      await sleep(1000 * 2 ** (attempt - 1))
    }
  }
  return { ok: false, error: lastError }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const urls = readTexInstallerUrls()
    let failed = false
    for (const item of urls) {
      const result = await checkUrl(item)
      if (result.ok) {
        console.log(`${item.label}: ${result.status} after ${result.attempt} attempt${result.attempt === 1 ? '' : 's'}`)
        console.log(`  ${item.url}`)
        if (result.finalUrl !== item.url) console.log(`  mirror: ${result.finalUrl}`)
      } else {
        failed = true
        console.error(`${item.label}: failed after ${ATTEMPTS} attempts: ${result.error}`)
        console.error(`  ${item.url}`)
      }
    }
    if (failed) process.exitCode = 1
  } catch (error) {
    console.error(errorText(error))
    process.exitCode = 1
  }
}
