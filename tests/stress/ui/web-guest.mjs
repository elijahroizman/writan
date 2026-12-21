// The web build for guests (VITE_WEB=1): someone opens a link and edits a Word document, a
// presentation and a workbook shared from the app's browser version, through the standalone relay.
// Checks the onboarding asks once and remembers in cookies, that edits go both ways, what the page
// says when sharing stops, and what its analytics send.
//
//   cd src-tauri && cargo run --example collab_relay -- --port 47812
//   VITE_TEST_HOOKS=1 npx vite build && npx vite preview --port 4310 --outDir dist
//   VITE_WEB=1 VITE_TEST_HOOKS=1 npx vite build --outDir dist-web && npx vite preview --port 4311 --outDir dist-web
//   WRITAN_URL=http://localhost:4310/ WEB_URL=http://localhost:4311/ node tests/stress/ui/web-guest.mjs
//
// SHOTS=dir saves cropped screenshots.
import { createServer } from 'node:net'
import { launch, start, check, done, giveName } from './harness.mjs'

const WEB = process.env.WEB_URL ?? 'http://localhost:4311/'
const shots = process.env.SHOTS
const a = await launch({ tauri: false })
const b = await launch({
  tauri: false,
  viewport: { width: 1280, height: 900 },
  init: () => {
    window.__analyticsTest = { key: 'phc_test' }
    window.sentReports = []
    window.__renderReportTest = {
      send: (zip) => {
        window.sentReports.push([...zip])
        return { number: 43, duplicate: false }
      },
    }
  },
})
const logs = []
b.page.on('pageerror', (e) => logs.push(`[pageerror web] ${e.message}`))
// Leaving asks once sharing has stopped (WebApp's beforeunload); the test leaves anyway.
const asked = []
b.page.removeAllListeners('dialog')
b.page.on('dialog', (d) => {
  asked.push(d.type())
  void d.accept()
})
const posted = []
await b.context.route('https://us.i.posthog.com/**', async (route) => {
  posted.push(JSON.parse(route.request().postData() ?? '{}'))
  await route.fulfill({ status: 200, body: '{}', headers: { 'access-control-allow-origin': '*' } })
})

async function shareActive(page, name) {
  await page.getByRole('button', { name: 'Share on your network' }).click()
  const panel = page.getByRole('dialog', { name: 'Share on your network' })
  await panel.getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(page, name)
  const invite = page.getByLabel('Invite link', { exact: true })
  await invite.waitFor()
  const link = await invite.inputValue()
  await page.keyboard.press('Escape')
  return link
}

// A fresh load each time, as opening a link does.
let loads = 0
const open = (invite) => b.page.goto(`${WEB}?load=${++loads}#${encodeURIComponent(invite)}`)
const docText = (page) => page.locator('.docx-pages').innerText()

try {
  await start(a.page)

  // ── The landing page takes a bare six-digit code, spaces and all.
  await b.page.goto(WEB)
  const landing = b.page.locator('.web-card')
  await landing.getByLabel('Have a code instead?').fill('12')
  await landing.getByRole('button', { name: 'Join document' }).click()
  check('a short code says what a code is', /six digits/.test(await landing.innerText()))
  await landing.getByLabel('Have a code instead?').fill('123 456')
  await b.page.evaluate(() => (window.__beforeCodeJoin = true))
  await landing.getByRole('button', { name: 'Join document' }).click()
  await b.page.waitForFunction(() => !window.__beforeCodeJoin && location.hash === '#123456')
  check('a typed code joins like its link', true)

  // ── A page that waits: a relay that never answers.
  const silent = createServer(() => {}).listen(0)
  await new Promise((r) => silent.once('listening', r))
  await b.page.goto(`${WEB}#${encodeURIComponent(`ws://127.0.0.1:${silent.address().port}/v1/abc?token=x`)}`)
  const onboarding = b.page.getByRole('form', { name: 'Edit together in Writan' })
  await onboarding.waitFor()
  check('a first visit asks for a name and analytics', (await onboarding.getByLabel('Your name').count()) === 1 && (await onboarding.getByRole('switch').count()) === 1)
  await onboarding.getByLabel('Your name').fill('Bo')
  const usage = onboarding.getByRole('switch')
  if ((await usage.getAttribute('aria-checked')) !== 'true') await usage.click()
  if (shots) await onboarding.screenshot({ path: `${shots}/onboarding.png` })
  await onboarding.getByRole('button', { name: 'Continue' }).click()
  await b.page.getByRole('heading', { name: 'Joining…' }).waitFor()
  check('joining says it’s finding the document', /Finding the document/.test(await b.page.locator('.web-card').innerText()))
  if (shots) await b.page.locator('.web-card').screenshot({ path: `${shots}/waiting.png` })
  const cookies = Object.fromEntries((await b.context.cookies()).map((c) => [c.name, c.value]))
  check('the name and choice are cookies', cookies.writan_name === 'Bo' && (cookies.writan_analytics === '1' || cookies.writan_analytics === '0'), JSON.stringify(cookies))
  silent.close()

  // ── Word
  await a.page.getByRole('button', { name: /New document/ }).first().click()
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await a.page.keyboard.type('Hello from Ada.')
  await a.page.keyboard.press('Enter')
  await a.page.keyboard.type('Host end.')
  const invite = await shareActive(a.page, 'Ada')
  await open(invite)
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Hello from Ada.'))
  check('a second visit doesn’t ask again', (await b.page.getByRole('form', { name: 'Edit together in Writan' }).count()) === 0)
  check('the bar names the document', (await b.page.locator('.web-title-text').innerText()).length > 0, await b.page.locator('.web-title-text').innerText())
  check('the bar has Download Writan', (await b.page.getByRole('button', { name: 'Download Writan' }).count()) === 1)
  check('no tabs, Home or Settings', (await b.page.locator('.tab-home, .tabs, .new-tab-btn').count()) === 0)

  // A guest gets the same consent-first rendering report as the app's user.
  check('the bar has Looks wrong', (await b.page.getByRole('button', { name: 'Looks wrong' }).count()) === 1)
  await b.page.getByRole('button', { name: 'Looks wrong' }).click()
  await b.page.locator('.render-report-dialog').waitFor()
  await b.page.getByRole('button', { name: 'Send report' }).waitFor({ state: 'visible' })
  await b.page.locator('.render-report-preview img').waitFor()
  check('preparing the web report sends nothing', (await b.page.evaluate(() => window.sentReports.length)) === 0)
  check('the web report names the document', /\.docx/.test(await b.page.locator('.render-report-facts').innerText()), await b.page.locator('.render-report-facts').innerText())
  check('the web report says it goes privately to the developer', (await b.page.locator('.render-report-facts').innerText()).includes('privately to Writan’s developer'))
  if (shots) await b.page.locator('.render-report-dialog').screenshot({ path: `${shots}/web-report.png` })
  await b.page.getByRole('button', { name: 'Cancel' }).click()
  check('cancelling the web report sends nothing', (await b.page.evaluate(() => window.sentReports.length)) === 0)
  await b.page.getByRole('button', { name: 'Looks wrong' }).click()
  await b.page.locator('.render-report-preview img').waitFor()
  await b.page.locator('.render-report-note').fill('Guest layout is shifted.')
  await b.page.getByRole('button', { name: 'Send report' }).click()
  await b.page.locator('.render-report-sent').waitFor()
  check('only the web report’s Send uploads', (await b.page.evaluate(() => window.sentReports.length)) === 1)
  await b.page.getByRole('button', { name: 'Done' }).click()
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' Bo from the web.')
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Bo from the web.'))
  check('the guest’s typing reaches the host', true)
  await a.page.keyboard.press('Control+End')
  await a.page.keyboard.type(' Ada again.')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Ada again.'))
  check('both copies end the same', (await docText(a.page)) === (await docText(b.page)))

  // A dropped connection comes back without losing what either side typed meanwhile.
  const tabId = await b.page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  check('the test can drop the guest', await b.page.evaluate((id) => window.__collabTest.drop(id, true), tabId))
  await b.page.locator('.collab-banner').waitFor()
  check('the page says it is reconnecting', /Reconnecting/.test(await b.page.locator('.collab-banner').innerText()), await b.page.locator('.collab-banner').innerText())
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' Bo while offline.')
  await a.page.keyboard.press('Control+Home')
  await a.page.keyboard.type('Ada while Bo was away. ')
  // Wait until the relay has these changes, so the reconnecting guest's welcome is what catches it up.
  await a.page.waitForFunction(() => !window.__docxEditor.doc.collabPending())
  check('the test can reconnect the guest', await b.page.evaluate((id) => window.__collabTest.reconnect(id), tabId))
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Bo while offline.'))
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Ada while Bo was away.'))
  await b.page.waitForFunction(() => window.__collab.useCollab.getState()[window.__workspace.useWorkspace.getState().activeId]?.status === 'live')
  check('both copies still end the same after reconnecting', (await docText(a.page)) === (await docText(b.page)))
  await a.page.keyboard.press('Control+End')
  await a.page.keyboard.type(' Ada after reconnecting.')
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Ada after reconnecting.'))
  await b.page.locator('.docx-content-mount').click({ position: { x: 200, y: 120 } })
  await b.page.keyboard.press('Control+End')
  await b.page.keyboard.type(' Bo after reconnecting.')
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Bo after reconnecting.'))
  check('both ways still edit after reconnecting', (await docText(a.page)) === (await docText(b.page)))
  // Tracked changes carry the name each person gave, the guest's from the onboarding.
  await a.page.getByRole('switch', { name: 'Track changes' }).click()
  await b.page.waitForFunction(() => window.__docxEditor.state.tracking)
  await b.page.keyboard.type(' Tracked by Bo.')
  await a.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('Tracked by Bo.'))
  const signed = await a.page.evaluate(() => window.__docxEditor.revisions().map((r) => [r.author, r.text.trim()]))
  check('a guest’s tracked change is signed with their name', signed.some(([author, text]) => author === 'Bo' && text === 'Tracked by Bo.'), JSON.stringify(signed))
  await a.page.getByRole('switch', { name: 'Track changes' }).click()
  await b.page.waitForFunction(() => !window.__docxEditor.state.tracking)
  await b.page.waitForFunction(() => document.querySelector('.share-faces .share-avatar'))
  check('the guest sees who’s here', (await b.page.locator('.share-faces .share-avatar').count()) >= 1)
  if (shots) await b.page.screenshot({ path: `${shots}/word.png`, clip: { x: 0, y: 0, width: 1280, height: 560 } })
  // Download Writan goes to the releases page.
  const popup = b.context.waitForEvent('page')
  await b.page.getByRole('button', { name: 'Download Writan' }).click()
  const releases = await popup
  check('Download Writan opens the releases page', releases.url().startsWith('https://github.com/elijahroizman/writan/releases'), releases.url())
  await releases.close()
  // The host stops: the page says so and offers a copy, and keeps the document.
  await a.page.getByRole('button', { name: 'Shared on your network' }).click()
  await a.page.getByRole('button', { name: 'Stop sharing' }).click()
  await b.page.locator('.collab-banner').waitFor()
  check('the page says sharing stopped', /shared|stopped/i.test(await b.page.locator('.collab-banner').innerText()), await b.page.locator('.collab-banner').innerText())
  check('the document stays on screen', (await docText(b.page)).includes('Ada again.'))
  const downloaded = b.page.waitForEvent('download')
  await b.page.locator('.web-bar').getByRole('button', { name: 'Download a copy' }).click()
  check('Download a copy saves a .docx', (await (await downloaded).suggestedFilename()).endsWith('.docx'))
  if (shots) await b.page.screenshot({ path: `${shots}/ended.png`, clip: { x: 0, y: 0, width: 1280, height: 200 } })

  asked.length = 0

  // ── PowerPoint
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: 'New presentation', exact: true }).first().click()
  await a.page.waitForFunction(() => window.__slides?.slides?.length >= 1)
  const deck = await shareActive(a.page, 'Ada')
  await open(deck)
  check('leaving after sharing stopped asks first', asked.includes('beforeunload'), asked.join())
  await b.page.waitForFunction(() => window.__slides?.slides?.length >= 1)
  const before = await a.page.evaluate(() => window.__slides.slides.length)
  await b.page.evaluate(() => window.__slides.run({ cmd: 'addSlide', after: 0, layout: null }))
  await a.page.waitForFunction((n) => window.__slides.slides.length === n + 1, before)
  check('a slide the web guest adds shows for the host', true)
  await a.page.evaluate(() => window.__slides.run({ cmd: 'addSlide', after: 0, layout: null }))
  await b.page.waitForFunction((n) => window.__slides.slides.length === n + 2, before)
  check('a slide the host adds shows for the web guest', true)
  if (shots) await b.page.screenshot({ path: `${shots}/slides.png`, clip: { x: 0, y: 0, width: 1280, height: 560 } })

  // ── Excel
  await a.page.getByRole('tab', { name: 'Home' }).click()
  await a.page.getByRole('button', { name: /New workbook/ }).first().click()
  await a.page.waitForFunction(() => window.__sheets)
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 0, col: 0, text: '2' }))
  const book = await shareActive(a.page, 'Ada')
  await open(book)
  await b.page.waitForFunction(() => window.__sheets && JSON.parse(window.__sheets.doc.cell(0, 0, 0)).display === '2')
  await b.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 1, col: 0, text: '=A1*21' }))
  await a.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 1, 0)).display === '42')
  check('a formula the web guest types computes on the host', true)
  await a.page.evaluate(() => window.__sheets.run({ cmd: 'input', sheet: 0, row: 2, col: 0, text: 'from Ada' }))
  await b.page.waitForFunction(() => JSON.parse(window.__sheets.doc.cell(0, 2, 0)).display === 'from Ada')
  check('the host’s cell reaches the web guest', true)
  if (shots) await b.page.screenshot({ path: `${shots}/sheets.png`, clip: { x: 0, y: 0, width: 1280, height: 560 } })

  // ── Analytics
  await b.page.evaluate(() => window.__analytics.flushAnalytics())
  const events = posted.flatMap((p) => p.batch ?? [])
  const names = events.map((e) => e.event)
  const choice = (await b.context.cookies()).find((c) => c.name === 'writan_analytics')?.value
  check('the onboarding’s choice is kept', choice === '1', choice)
  {
    check('the web build sends web_opened and web_joined', names.includes('web_opened') && names.includes('web_joined'), names.join())
    check('every web event says it’s from the web', events.every((e) => e.properties.surface === 'web' && e.properties.$lib === 'writan-web'), JSON.stringify(events[0]?.properties))
    const id = (await b.context.cookies()).find((c) => c.name === 'writan_aid')?.value
    check('the ID is the cookie', !!id && events.every((e) => e.properties.distinct_id === id), id)
    check('no names in what’s sent', !JSON.stringify(events).includes('Ada') && !JSON.stringify(events).includes('"Bo"'))
  }
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}

a.logs.push(...logs, ...b.logs.filter((l) => !l.includes('[popup]')))
await b.browser.close()
await done(a.browser, a.logs)
