// Resolve the next build on Writan's existing iOS train, including uploads made outside Actions.
import { sign } from 'node:crypto'
import { writeFileSync, readFileSync, appendFileSync } from 'node:fs'

const { ASC_KEY_ID: kid, APPLE_API_ISSUER: iss, ASC_KEY, RUNNER_TEMP, GITHUB_OUTPUT } = process.env
const bundle = readFileSync('ios/App/App.xcodeproj/project.pbxproj', 'utf8').match(/PRODUCT_BUNDLE_IDENTIFIER = ([^;]+);/)?.[1]
if (!bundle) throw Error('Missing iOS app identifier')
const path = RUNNER_TEMP + '/AuthKey_' + kid + '.p8'
const raw = ASC_KEY.trim().replaceAll('\\n', '\n')
const key = raw.includes('BEGIN') ? raw : Buffer.from(raw, 'base64').toString()
const encode = (obj) => Buffer.from(JSON.stringify(obj)).toString('base64url')
const now = Math.floor(Date.now() / 1000)
const token = encode({ alg: 'ES256', kid, typ: 'JWT' }) + '.' + encode({ iss, aud: 'appstoreconnect-v1', iat: now, exp: now + 600 })
const signature = sign('sha256', Buffer.from(token), { key, dsaEncoding: 'ieee-p1363' }).toString('base64url')
async function get(resource, body) {
  const result = await fetch('https://api.appstoreconnect.apple.com/v1/' + resource, {
    method: body ? 'POST' : 'GET',
    headers: { Authorization: 'Bearer ' + token + '.' + signature, 'Content-Type': 'application/json' },
    body: body && JSON.stringify(body),
  })
  if (!result.ok) throw Error('App Store Connect returned ' + result.status)
  return result.json()
}
const { data: apps } = await get('apps?filter[bundleId]=' + encodeURIComponent(bundle))
if (apps.length !== 1 || apps[0].attributes.bundleId !== bundle) throw Error('Existing Writan app not found')
// Check Apple's processing result separately from the upload command. Never upload a
// second copy on a timeout or answer an export compliance question on someone's behalf.
if (process.env.VERIFY_BUILD) {
  for (let attempt = 0; attempt < 25; attempt++) {
    const result = await get('builds?filter[app]=' + apps[0].id + '&filter[version]=' + encodeURIComponent(process.env.VERIFY_BUILD) + '&include=preReleaseVersion')
    const release = result.included?.find(t => t.attributes.platform === 'IOS' && t.attributes.version === process.env.VERSION)
    const match = release && result.data.find(b => b.relationships.preReleaseVersion.data?.id === release.id)
    if (match) {
      const state = match.attributes.processingState
      console.log('Build', process.env.VERIFY_BUILD, state)
      if (state === 'VALID') {
        const detail = await get('builds/' + match.id + '/buildBetaDetail')
        console.log('Internal TestFlight status:', detail.data.attributes.internalBuildState)
        process.exit(0)
      }
      if (state !== 'PROCESSING') throw Error('App Store Connect did not accept the uploaded build.')
    }
    await new Promise(resolve => setTimeout(resolve, 15000))
  }
  console.warn('::warning::Upload completed. Processing is still pending in App Store Connect.')
  process.exit(0)
}

const { data, included } = await get('builds?filter[app]=' + apps[0].id + '&sort=-uploadedDate&limit=100&include=preReleaseVersion')
const ios = new Map(included.filter((t) => t.attributes.platform === 'IOS').map((t) => [t.id, t.attributes.version]))
const train = (b) => ios.get(b.relationships.preReleaseVersion.data?.id)
const version = train(data.find(train))
const build = Math.max(...data.filter((b) => train(b) === version).map((b) => Number(b.attributes.version.split('.')[0]))) + 1
if (!Number.isSafeInteger(build) || !/^\d+(\.\d+){1,2}$/.test(version)) throw Error('Expected an existing iOS train with integer builds')
console.log('Preparing', bundle, version, 'build', build)
appendFileSync(GITHUB_OUTPUT, 'version=' + version + '\nbuild=' + build + '\n')
writeFileSync(path, key, { mode: 0o600 })
// An ad hoc export only installs on devices in its profile. Register the requested test device first.
const udid = process.env.DEVICE_UDID
if (udid) {
  if (!/^[0-9A-Fa-f-]{25,40}$/.test(udid)) throw Error('Invalid device UDID')
  const { data: found } = await get('devices?filter[udid]=' + encodeURIComponent(udid))
  if (found.length) console.log('Device already registered:', found[0].attributes.name)
  else {
    await get('devices', { data: { type: 'devices', attributes: { name: 'Writan test ' + udid.slice(-6), udid, platform: 'IOS' } } })
    console.log('Registered device', udid)
  }
}
