// Getting a document back from whoever has it (collab-handover.mjs), when that's awkward: they go on typing
// meanwhile, the owner can't have it at first or loses the connection, or opens it again while it's still on its way.
import { copyFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { appsTogether, check, done, open, settled, tabs } from './harness.mjs'

const { dir, people } = await appsTogether('collab-handover-back', 3)
const [mia, tom, lee] = people
const same = async () => {
  const texts = () => Promise.all(people.map((p) => p.text()))
  const now = await settled(texts, (t) => t.every((x) => x === t[0]))
  return now.every((x) => x === now[0])
}
/** What this person's Writan does when it's asked to have a document: takes a while, or can't. */
const whenAsked = (who, how) =>
  who.page.evaluate((how) => {
    window.__stand ??= window.__TAURI_INTERNALS__.invoke
    const real = window.__stand
    window.__TAURI_INTERNALS__.invoke = async (cmd, ...rest) => {
      if (cmd !== 'collab_ready' || !how) return real(cmd, ...rest)
      window.__asked = (window.__asked ?? 0) + 1
      if (how === 'cannot') throw 'no room'
      if (how !== 'drops') await new Promise((r) => setTimeout(r, how))
      const answer = await real(cmd, ...rest)
      // Its answer goes out, and the connection is gone before anything comes back.
      if (how === 'drops') setTimeout(() => window.__collabTest.drop(Object.keys(window.__collab.useCollab.getState())[0]))
      return answer
    }
  }, how)
const asked = (who) => settled(() => who.page.evaluate(() => window.__asked ?? 0), (n) => n > 0)
const has = async (who) => (await settled(() => who.share(), (s) => s?.role === 'host' && s.status === 'live')).role === 'host'
const stoodIn = async (who) => (await settled(() => who.share(), (s) => !!s?.keeper && s.status === 'live'))?.keeper === 'Mia'

try {
  const plan = join(dir, 'Plan.docx')
  copyFileSync(fileURLToPath(new URL('../samples/L1-layout-check.docx', import.meta.url)), plan)
  await open(mia.page, plan)
  await mia.ready()
  check('Mia shares, Tom joins, then Lee', (await mia.shareIt('Mia')) && (await tom.join('Tom')) && (await lee.join('Lee')))

  // ── Opened again while it's on its way
  await whenAsked(tom, 1500)
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)
  await open(mia.page, plan)
  await mia.ready()
  check('opened again while it’s on its way, it’s still the shared one', await has(mia))
  await mia.type('At once.')
  check('with everyone in it', (await tom.has('At once.')) && (await lee.has('At once.')))
  await whenAsked(tom, null)

  // ── The owner can't have it
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)
  check('Tom has it', await stoodIn(tom))
  await whenAsked(mia, 'cannot')
  await open(mia.page, plan)
  await mia.ready()
  await asked(mia)
  await tom.type('Tom goes on.')
  await lee.type('Lee too.')
  check('when Mia can’t have it, it goes on at Tom’s with Mia in it', (await mia.has('Tom goes on.')) && (await mia.has('Lee too.')) && (await same()))
  check('and Tom still has it', (await stoodIn(tom)) && (await lee.live()) && (await mia.share()).role === 'guest')
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)

  // ── Typing while it's taken back
  await whenAsked(mia, 1500)
  await mia.page.evaluate(() => (window.__asked = 0))
  await open(mia.page, plan)
  await mia.ready()
  await asked(mia)
  await tom.type('While it moves.')
  await lee.type('Lee as well.')
  check('Mia gets it', await has(mia))
  check('with what they typed while it moved', (await mia.has('While it moves.')) && (await mia.has('Lee as well.')) && (await same()))
  check('and it’s still one document for everyone', (await Promise.all(people.map((p) => tabs(p.page)))).every((t) => t.length === 1) && (await tom.live()) && (await lee.live()))

  // ── Mia's connection drops while Mia is asked, and right after answering
  for (const [how, said, word] of [
    [1500, 'while Mia is asked', 'Asked.'],
    ['drops', 'after Mia said yes', 'Yes.'],
  ]) {
    await whenAsked(mia, null)
    await mia.close()
    await settled(() => tabs(mia.page), (t) => !t.length)
    check('Tom has it once more', await stoodIn(tom))
    await whenAsked(mia, how)
    await mia.page.evaluate(() => (window.__asked = 0))
    await open(mia.page, plan)
    await mia.ready()
    await asked(mia)
    if (how !== 'drops') check('the connection drops', await mia.page.evaluate(() => window.__collabTest.drop(Object.keys(window.__collab.useCollab.getState())[0])))
    await tom.type(word)
    check(`the connection drops ${said}: it’s Mia’s all the same`, await has(mia))
    check('and nobody is left behind', (await mia.has(word)) && (await same()) && (await tom.live()) && (await lee.live()) && !(await tom.share()).keeper)
  }

  // ── Mia's own Writan and whoever had it say that it's Mia's in the same moment
  await whenAsked(mia, null)
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)
  await stoodIn(tom)
  await mia.page.evaluate(() => {
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = (cmd, args, ...rest) => {
      if (cmd === 'collab_known' && args.at) for (const wait of [0, 1, 20]) setTimeout(() => window.__news(args.session), wait)
      return real(cmd, args, ...rest)
    }
  })
  await open(mia.page, plan)
  await mia.ready()
  check('told twice at once, Mia still has it', await has(mia))
  await tom.type('Told twice.')
  await mia.page.waitForTimeout(500)
  check('and it goes on', (await mia.has('Told twice.')) && (await same()) && (await mia.share()).status === 'live' && (await lee.live()))

  // ── Mia closes it in the moment it's back, before Mia's own copy is in it
  await whenAsked(mia, null)
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)
  await stoodIn(tom)
  await mia.page.evaluate(() => {
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = (cmd, ...rest) => {
      const { useWorkspace } = window.__workspace
      // Mia's page is about to join it as its host.
      if (cmd === 'collab_connect' && !window.__closed) window.__closed = useWorkspace.getState().closeTab()
      return real(cmd, ...rest)
    }
  })
  await open(mia.page, plan)
  await settled(() => tabs(mia.page), (t) => t.length)
  await settled(() => tabs(mia.page), (t) => !t.length)
  await tom.type('Once more.')
  check('closed again in the moment it’s back, it goes on at Tom’s', (await stoodIn(tom)) && (await lee.has('Once more.')) && (await lee.live()))
  // A save that the session doesn't know of would look like someone else's change to the file.
  await open(mia.page, plan)
  await mia.ready()
  check('and Mia’s file is still the shared one', (await has(mia)) && (await mia.has('Once more.')))

  // ── Mia keeps AI agents out of it (agents-kept-out-shared.mjs), which goes for everyone wherever it is
  const agents = (on) => mia.page.evaluate((on) => window.__workspace.letAgentsIn(window.__workspace.useWorkspace.getState().tabs[0], on), on)
  const heard = async (who, on) => (await settled(() => who.share(), (s) => s?.agents === on && s.status === 'live'))?.agents === on
  await whenAsked(mia, null)
  await agents(false)
  check('everyone hears that agents stay out', (await heard(tom, false)) && (await heard(lee, false)))
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)
  check('also while Tom has it', (await stoodIn(tom)) && (await heard(tom, false)) && (await heard(lee, false)))
  await open(mia.page, plan)
  await mia.ready()
  await has(mia)
  await mia.page.locator('.tab.active').click({ button: 'right' })
  const item = mia.page.getByRole('menuitemcheckbox', { name: 'Let agents in' })
  check('and it’s still Mia’s to change', (await item.getAttribute('aria-checked')) === 'false' && (await item.isEnabled()))
  await item.click()
  check('which everyone hears too', (await heard(tom, true)) && (await heard(lee, true)))

  // Also while Tom has it with Mia in it, and when Mia chose it before coming back
  await mia.page.keyboard.press('Escape')
  await mia.close()
  await settled(() => tabs(mia.page), (t) => !t.length)
  await stoodIn(tom)
  await whenAsked(mia, 'cannot')
  await mia.page.evaluate(() => (window.__asked = 0))
  await open(mia.page, plan)
  await mia.ready()
  await asked(mia)
  await settled(() => mia.share(), (s) => s?.role === 'guest' && s.status === 'live')
  await agents(false)
  check('Mia’s word counts while Tom has it', (await mia.share()).role === 'guest' && (await heard(tom, false)) && (await heard(lee, false)))
  await agents(true)
  check('both ways', (await heard(tom, true)) && (await heard(lee, true)))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
  if (process.env.SHOTS) for (const [i, p] of people.entries()) await p.page.screenshot({ path: `${process.env.SHOTS}/b${i}.png` })
}
await Promise.all([tom, lee].map((p) => p.browser.close()))
await done(mia.browser, people.flatMap((p) => p.logs).filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket|no room|Unreadable/.test(l)))
