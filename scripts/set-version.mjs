// Set a nightly version in every manifest that carries the app's version, then
// let Cargo write it into the lock file. Used by the nightly and the native builds.
import { execFileSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'

const version = process.argv[2] ?? ''
if (!/^\d+\.\d+\.\d+-nightly\.\d{12}$/.test(version)) throw new Error(`not a nightly version: ${version}`)
for (const f of ['package.json', 'desktop/services/desktop.json']) {
  const j = JSON.parse(readFileSync(f, 'utf8'))
  j.version = version
  writeFileSync(f, JSON.stringify(j, null, 2) + '\n')
}
for (const f of ['desktop/app/Cargo.toml', 'desktop/services/Cargo.toml']) {
  const toml = readFileSync(f, 'utf8')
  const next = toml.replace(/^version = ".*"$/m, `version = "${version}"`)
  if (next === toml) throw new Error(`no version line in ${f}`)
  writeFileSync(f, next)
}
execFileSync('cargo', ['metadata', '--format-version', '1', '--manifest-path', 'desktop/app/Cargo.toml'], { stdio: ['ignore', 'ignore', 'inherit'] })
