#!/usr/bin/env node
// Publishes the web build (npm run build:web, into dist-web/) on Cloudflare Pages, in the project
// `writan`, under this version's own address: 1.0.1 at https://v1-0-1.writan.pages.dev,
// 1.0.1-nightly.202611300930 at https://v1-0-1-n202611300930.writan.pages.dev. Each release's build
// stays there, so a link from any release opens a build whose engine is the sharer's (see
// docs/internals/web.md). --production also makes it https://writan.pages.dev, which stable
// releases do.
//
// Needs CLOUDFLARE_API_TOKEN (Account › Cloudflare Pages › Edit) and CLOUDFLARE_ACCOUNT_ID.
// Creates the project the first time.
//
//   node scripts/deploy-web.mjs [--production]

import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const PROJECT = 'writan'
const WRANGLER = 'wrangler@4.40.0'
const { version } = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'))
// The same as webAlias in src/collab/webLink.ts, which the app's links use.
const alias = 'v' + version.toLowerCase().replace(/-nightly\./, '-n').replace(/[^a-z0-9]+/g, '-')
if (alias.length > 28) throw new Error(`${alias} is longer than the 28 characters a Pages address keeps`)

const token = process.env.CLOUDFLARE_API_TOKEN
const account = process.env.CLOUDFLARE_ACCOUNT_ID
if (!token || !account) throw new Error('Set CLOUDFLARE_API_TOKEN and CLOUDFLARE_ACCOUNT_ID.')
const out = join(root, 'dist-web')
if (!existsSync(join(out, 'index.html'))) throw new Error('Build it first: npm run build:web')

// The built files' names change with their contents, so they keep. The page itself doesn't.
writeFileSync(
  join(out, '_headers'),
  `/assets/*
  Cache-Control: public, max-age=31536000, immutable
/engine.json
  Access-Control-Allow-Origin: *
  Cache-Control: no-cache
/*
  X-Content-Type-Options: nosniff
  Referrer-Policy: no-referrer
`,
)

const api = `https://api.cloudflare.com/client/v4/accounts/${account}/pages/projects`
const headers = { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' }
const found = await fetch(`${api}/${PROJECT}`, { headers })
if (found.status === 404) {
  const made = await fetch(api, { method: 'POST', headers, body: JSON.stringify({ name: PROJECT, production_branch: 'main' }) })
  if (!made.ok) throw new Error(`Couldn't create the Pages project: ${made.status} ${await made.text()}`)
  console.log(`Created the Pages project ${PROJECT}.`)
} else if (!found.ok) {
  throw new Error(`Couldn't read the Pages project: ${found.status} ${await found.text()}`)
}

const deploy = (branch) =>
  execFileSync('npx', ['-y', WRANGLER, 'pages', 'deploy', out, '--project-name', PROJECT, '--branch', branch, '--commit-dirty=true'], {
    cwd: root,
    stdio: 'inherit',
    env: { ...process.env, CLOUDFLARE_API_TOKEN: token, CLOUDFLARE_ACCOUNT_ID: account },
  })

deploy(alias)
console.log(`Published ${version} at https://${alias}.${PROJECT}.pages.dev`)
if (process.argv.includes('--production')) {
  deploy('main')
  console.log(`and at https://${PROJECT}.pages.dev`)
}
