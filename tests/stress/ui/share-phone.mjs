// The iPhone handoff QR in the desktop Share panel. The Tauri bridge is fake here, so the
// session never really joins: collab_connect stays quiet while the panel shows the published code.
import { mkdirSync, readFileSync } from 'node:fs'
import qrcode from 'qrcode-generator'
import { launch, start, check, done, shot } from './harness.mjs'

mkdirSync(process.env.SCREENSHOT_DIR ?? 'artifacts', { recursive: true })

const fakeShare = () => {
  window.__fake.savePath = '/tmp/writan-camera-handoff.docx'
  const internals = window.__TAURI_INTERNALS__
  const original = internals.invoke.bind(internals)
  internals.invoke = async (cmd, args, opts) => {
    if (cmd === 'collab_share') {
      return {
        session: 'phone-test-session',
        token: 'phone-test-token',
        hostKey: 'phone-test-host-key',
        port: 47812,
        localUrl: 'ws://127.0.0.1:47812/v1/phone-test-session',
        inviteUrl: 'writan-p2p://phone-test',
        code: '482913',
        addresses: [],
        internet: true,
        internetError: null,
      }
    }
    return original(cmd, args, opts)
  }
}

const a = await launch({ init: fakeShare })
try {
  await start(a.page)
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Camera handoff document.')

  await a.page.getByRole('button', { name: 'Share' }).click()
  const panel = a.page.getByRole('dialog', { name: 'Share' })
  await panel.getByLabel('Your name').fill('Ada')
  await panel.getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await panel.locator('.share-phone img').waitFor()

  const src = await panel.locator('.share-phone img').getAttribute('src')
  check('the QR code is an inline SVG', src?.startsWith('data:image/svg+xml;utf8,'), src?.slice(0, 80))
  const version = JSON.parse(readFileSync(new URL('../../../package.json', import.meta.url), 'utf8')).version
  const alias = 'v' + version.toLowerCase().replace(/-nightly\./, '-n').replace(/[^a-z0-9]+/g, '-')
  const link = 'writan://open-shared-document?link=' + encodeURIComponent(`https://${alias}.writan.pages.dev/#482913`)
  const expectedQr = qrcode(0, 'M')
  expectedQr.addData(link)
  expectedQr.make()
  const expected = 'data:image/svg+xml;utf8,' + encodeURIComponent(expectedQr.createSvgTag(1, 1))
  check('the QR code contains the iPhone deep link and real shared-document link', src === expected, decodeURIComponent(src?.split(',')[1] ?? '').slice(0, 160))
  check('the panel points iPhone cameras at the same shared document', (await panel.locator('.share-phone-text').innerText()).includes('The same document opens in the Writan app.'))

  await shot(a.page, `${process.env.SCREENSHOT_DIR ?? 'artifacts'}/share-phone-qr.png`, panel.locator('.share-phone'))
} finally {
  await done(a.browser, a.logs)
}
