// Resolve the current TestFlight train, including builds uploaded outside Actions.
import { sign } from 'node:crypto'
import { appendFileSync } from 'node:fs'

const env = process.env
const encode = (obj) => Buffer.from(JSON.stringify(obj)).toString('base64url')
const api = 'https://api.appstoreconnect.apple.com/v1/'
async function lookup(prefix, issuer) {
  const kid = env[prefix + '_ID']
  let key = env[prefix]?.trim().replaceAll('\\n', '\n')
  if (!key || !kid) return
  if (!key.includes('BEGIN')) key = Buffer.from(key, 'base64').toString()
  const now = Math.floor(Date.now() / 1000)
  const token = encode({ alg: 'ES256', kid, typ: 'JWT' }) + '.' + encode({
    ...(issuer ? {iss: issuer} : {sub:'user'}), aud:'appstoreconnect-v1', iat:now, exp:now + 600
  })
  const signature = sign('sha256',Buffer.from(token),{key,dsaEncoding:'ieee-p1363'}).toString('base64url')
  const headers = { Authorization: 'Bearer ' + token + '.' + signature }
  const list = await fetch(api + 'apps?limit=200',{headers})
  if (!list.ok) { console.log(prefix, issuer ? 'team' : 'individual',list.status); return }
  const apps = (await list.json()).data.filter(a => /writan/i.test(a.attributes.name))
  if (apps.length !== 1) {console.log('Matching apps', apps.length); return}
  const app = apps[0]
  const builds = await fetch(api+'builds?filter[app]='+app.id+'&sort=-uploadedDate&limit=10&include=preReleaseVersion',{headers})
  if (!builds.ok) {console.log('Build lookup', builds.status); return}
  const {data,included} = await builds.json()
  const train = included?.find(v=>v.attributes.platform==='IOS')
  const build = data.find(b=>b.relationships.preReleaseVersion.data?.id===train?.id)
  if (!train || !build) { console.log('No recent iOS train'); return }
  const values = {bundle:app.attributes.bundleId, version:train.attributes.version, latest:build.attributes.version, source:prefix, teamKey:!!issuer}
  console.log(values)
  for (const [key,value] of Object.entries(values)) appendFileSync(env.GITHUB_OUTPUT,key+'='+value+'\n')
  return true
}
for(const prefix of ['ASC_KEY','APPLE_API_KEY']) {
  for (const issuer of [env.APPLE_API_ISSUER,undefined]) {
    try { if(await lookup(prefix,issuer)) process.exit(0) }
    catch { console.log('Could not read app metadata with',prefix) }
  }
}
throw Error('Could not identify a unique Writan iOS app with an existing TestFlight build')
