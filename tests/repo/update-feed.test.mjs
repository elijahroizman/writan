import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const REPO_ROOT = resolve(fileURLToPath(new URL('../..', import.meta.url)))
const SCRIPT = join(REPO_ROOT, 'scripts/update-feed.sh')

function hasTool(cmd) {
  return spawnSync(cmd, ['--version'], { stdio: 'ignore' }).status === 0
}

const canRun = process.platform !== 'win32' && hasTool('bash') && hasTool('jq')

function runUpdateFeed({ tag, version, label, assets, sigs }) {
  const dir = mkdtempSync(join(tmpdir(), 'writan-update-feed-'))
  try {
    const bin = join(dir, 'bin')
    const out = join(dir, 'out')
    const sigDir = join(dir, 'sigs')
    mkdirSync(bin, { recursive: true })
    mkdirSync(out, { recursive: true })
    mkdirSync(sigDir, { recursive: true })

    writeFileSync(
      join(dir, 'release.json'),
      JSON.stringify({
        body: 'Release notes',
        isDraft: true,
        assets: assets.map((name) => ({ name, size: 1024 })),
      }),
    )
    for (const [name, content] of Object.entries(sigs)) {
      writeFileSync(join(sigDir, name), content)
    }

    const fakeGh = join(bin, 'gh')
    writeFileSync(
      fakeGh,
      `#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
  "release view")
    cat "${join(dir, 'release.json')}"
    ;;
  "release download")
    cp "${sigDir}"/*.sig . 2>/dev/null || true
    ;;
  *)
    echo "unexpected gh args: $*" >&2
    exit 1
    ;;
esac
`,
    )
    chmodSync(fakeGh, 0o755)

    const args = label ? [SCRIPT, tag, version, out, label] : [SCRIPT, tag, version, out]
    const res = spawnSync('bash', args, {
      env: {
        ...process.env,
        PATH: `${bin}:${process.env.PATH ?? ''}`,
        GITHUB_REPOSITORY: 'elijahroizman/writan',
        GH_TOKEN: 'test-token',
      },
      encoding: 'utf8',
    })
    const feedPath = join(out, 'latest.json')
    const feed = existsSync(feedPath) ? JSON.parse(readFileSync(feedPath, 'utf8')) : null
    return { status: res.status, stdout: res.stdout, stderr: res.stderr, feed }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

test('update-feed.sh includes Windows x64, Windows ARM64, and both macOS targets', { skip: !canRun }, () => {
  const version = '1.2.0'
  const files = [
    `Writan_${version}_x64-setup.exe`,
    `Writan_${version}_arm64-setup.exe`,
    'Writan_aarch64.app.tar.gz',
    'Writan_x64.app.tar.gz',
  ]
  const sigs = Object.fromEntries(files.map((f) => [`${f}.sig`, `sig:${f}`]))
  const res = runUpdateFeed({
    tag: `v${version}`,
    version,
    assets: [...files, ...Object.keys(sigs)],
    sigs,
  })
  assert.equal(res.status, 0, res.stderr)
  assert.equal(res.feed.version, version)
  const base = `https://github.com/elijahroizman/writan/releases/download/v${version}`
  assert.deepEqual(res.feed.platforms['windows-x86_64'], {
    url: `${base}/Writan_${version}_x64-setup.exe`,
    signature: `sig:Writan_${version}_x64-setup.exe`,
  })
  assert.deepEqual(res.feed.platforms['windows-x86_64-nsis'], res.feed.platforms['windows-x86_64'])
  assert.deepEqual(res.feed.platforms['windows-aarch64'], {
    url: `${base}/Writan_${version}_arm64-setup.exe`,
    signature: `sig:Writan_${version}_arm64-setup.exe`,
  })
  assert.deepEqual(res.feed.platforms['windows-aarch64-nsis'], res.feed.platforms['windows-aarch64'])
  assert.deepEqual(res.feed.platforms['darwin-aarch64'], {
    url: `${base}/Writan_aarch64.app.tar.gz`,
    signature: 'sig:Writan_aarch64.app.tar.gz',
  })
  assert.deepEqual(res.feed.platforms['darwin-x86_64'], {
    url: `${base}/Writan_x64.app.tar.gz`,
    signature: 'sig:Writan_x64.app.tar.gz',
  })
})

test('update-feed.sh uses the nightly label for both Windows installers', { skip: !canRun }, () => {
  const version = '1.2.0-nightly.202612141800'
  const label = '1.2.0-nightly-2026-12-14-1800'
  const tag = `v${label}`
  const files = [
    `Writan_${label}_x64-setup.exe`,
    `Writan_${label}_arm64-setup.exe`,
    'Writan_aarch64.app.tar.gz',
    'Writan_x64.app.tar.gz',
  ]
  const sigs = Object.fromEntries(files.map((f) => [`${f}.sig`, `sig:${f}`]))
  const res = runUpdateFeed({
    tag,
    version,
    label,
    assets: [...files, ...Object.keys(sigs)],
    sigs,
  })
  assert.equal(res.status, 0, res.stderr)
  assert.equal(res.feed.version, version)
  const base = `https://github.com/elijahroizman/writan/releases/download/${tag}`
  assert.equal(res.feed.platforms['windows-aarch64'].url, `${base}/Writan_${label}_arm64-setup.exe`)
  assert.equal(res.feed.platforms['windows-aarch64-nsis'].url, `${base}/Writan_${label}_arm64-setup.exe`)
})

test('update-feed.sh fails when the Windows ARM64 installer or signature is missing or empty', { skip: !canRun }, () => {
  const version = '1.2.0'
  const baseFiles = [
    `Writan_${version}_x64-setup.exe`,
    'Writan_aarch64.app.tar.gz',
    'Writan_x64.app.tar.gz',
  ]
  const armInstaller = `Writan_${version}_arm64-setup.exe`
  const baseSigs = Object.fromEntries(baseFiles.map((f) => [`${f}.sig`, `sig:${f}`]))

  // Missing installer and signature.
  const missingBoth = runUpdateFeed({
    tag: `v${version}`,
    version,
    assets: [...baseFiles, ...Object.keys(baseSigs)],
    sigs: baseSigs,
  })
  assert.notEqual(missingBoth.status, 0)
  assert.match(missingBoth.stdout + missingBoth.stderr, /Writan_1\.2\.0_arm64-setup\.exe/)
  assert.equal(missingBoth.feed, null)

  // Installer present, signature missing.
  const missingSig = runUpdateFeed({
    tag: `v${version}`,
    version,
    assets: [...baseFiles, armInstaller, ...Object.keys(baseSigs)],
    sigs: baseSigs,
  })
  assert.notEqual(missingSig.status, 0)
  assert.match(missingSig.stdout + missingSig.stderr, /Writan_1\.2\.0_arm64-setup\.exe/)
  assert.equal(missingSig.feed, null)

  // Installer present, signature empty.
  const emptySig = runUpdateFeed({
    tag: `v${version}`,
    version,
    assets: [...baseFiles, armInstaller, ...Object.keys(baseSigs), `${armInstaller}.sig`],
    sigs: { ...baseSigs, [`${armInstaller}.sig`]: '' },
  })
  assert.notEqual(emptySig.status, 0)
  assert.match(emptySig.stdout + emptySig.stderr, /Writan_1\.2\.0_arm64-setup\.exe/)
  assert.equal(emptySig.feed, null)
})
