// Sign a release, plugin or nightly with the existing minisign key pair.
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const manifest = fileURLToPath(new URL('./sign/Cargo.toml', import.meta.url))
const { plugins } = JSON.parse(readFileSync(new URL('../desktop/services/desktop.json', import.meta.url), 'utf8'))
execFileSync('cargo', ['run', '--locked', '--quiet', '--manifest-path', manifest, '--', ...process.argv.slice(2)], {
  stdio: 'inherit',
  env: { ...process.env, WRITAN_SIGNING_PUBLIC_KEY: plugins.updater.pubkey },
})
