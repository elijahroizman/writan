// Resolve the next build on Writan's existing iOS train, including uploads made outside Actions.
import { sign } from 'node:crypto'
import { writeFileSync, readFileSync, appendFileSync } from 'node:fs'

const { ASC_KEY_ID: kid, APPLE_API_ISSUER: iss, ASC_KEY, RUNNER_TEMP, GITHUB_OUTPUT } = process.env
const bundle = JSON.parse(readFileSync('capacitor.config.json')).appId
const path = RUNNER_TEMP + '/AuthKey_' + kid + '.p8'
const raw = ASC_KEY.trim().replaceAll('\\n', '\n')
const key = raw.includes('BEGIN') ? raw : Buffer.from(raw, 'base64').toString()
const encode = (obj) => Buffer.from(JSON.stringify(obj)).toString('base64url')
const now = Math.floor(Date.now() / 1000)
const token = encode({ alg: 'ES256', kid, typ: 'JWT' }) + '.' + encode({ iss, aud: 'appstoreconnect-v1', iat: now, exp: now + 600 })
const signature = sign('sha256', Buffer.from(token), { key, dsaEncoding: 'ieee-p1363' }).toString('base64url')
async function get(resource) {
  const result = await fetch('https://api.appstoreconnect.apple.com/v1/' + resource, {
    headers: { Authorization: 'Bearer ' + token + '.' + signature },
  })
  if (!result.ok) throw Error('App Store Connect returned ' + result.status)
  return result.json()
}
const { data: apps } = await get('apps?filter[bundleId]=' + encodeURIComponent(bundle))
if (apps.length !== 1 || apps[0].attributes.bundleId !== bundle) throw Error('Existing Writan app not found')
const { data, included } = await get('builds?filter[app]=' + apps[0].id + '&sort=-uploadedDate&limit=100&include=preReleaseVersion')
const ios = new Map(included.filter((t) => t.attributes.platform === 'IOS').map((t) => [t.id, t.attributes.version]))
const train = (b) => ios.get(b.relationships.preReleaseVersion.data?.id)
const version = train(data.find(train))
const build = Math.max(...data.filter((b) => train(b) === version).map((b) => Number(b.attributes.version.split(".")[0]))) + 1
if (!Number.isSafeInteger(build) || !/^\d+(\.\d+){1,2}$/.test(version)) throw Error('Expected an existing iOS train with integer builds')
console.log('Preparing', bundle, version, 'build', build)
appendFileSync(GITHUB_OUTPUT, 'version=' + version + '\nbuild=' + build + '\n')
writeFileSync(path, key, { mode: 0o600 })
