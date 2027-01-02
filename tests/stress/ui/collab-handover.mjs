// The person sharing closes their document, and whoever joined first has it for them: everyone goes on
// editing, and when the owner opens it again they get it back, with everything in their file.
//
// Every page has a relay and files of its own (`appsTogether` in harness.mjs). Build the relay first:
//   cd src-tauri && cargo build -p collab-relay
import { copyFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { appsTogether, check, done, open, settled, tabs } from './harness.mjs'

const { dir, people } = await appsTogether('collab-handover', 3)
const [mia, tom, lee] = people
/** Collects who came and left, as `who` was told. */
const listen = (who) =>
  who.page.evaluate(() => {
    window.__heard = []
    const { useArrivals } = window.__collab
    let last = Math.max(0, ...useArrivals.getState().map((a) => a.id))
    useArrivals.subscribe((all) => all.filter((a) => a.id > last).forEach((a) => ((last = a.id), window.__heard.push(`${a.peer.name} ${a.joined ? 'joined' : 'left'}`))))
  })
const heard = (who) => who.page.evaluate(() => window.__heard.splice(0).join())
const same = async (...all) => {
  const texts = () => Promise.all(all.map((p) => p.text()))
  const now = await settled(texts, (t) => t.every((x) => x === t[0]))
  return now.every((x) => x === now[0])
}
/** Someone closes it, and `next` has it for Mia then. */
const leaves = async (who, next) => {
  await who.close()
  await settled(() => tabs(who.page), (t) => !t.length)
  return (await settled(() => next.share(), (s) => !!s?.keeper && s.status === 'live')).keeper === 'Mia'
}

try {
  const plan = join(dir, 'Plan.docx')
  copyFileSync(fileURLToPath(new URL('../samples/L1-layout-check.docx', import.meta.url)), plan)
  await open(mia.page, plan)
  await mia.ready()
  check('Mia shares, Tom joins, then Lee', (await mia.shareIt('Mia')) && (await tom.join('Tom')) && (await lee.join('Lee')))
  await tom.type('From Tom.')
  await mia.has('From Tom.')

  // ── Closed, with people in it
  await Promise.all([tom, lee].map(listen))
  await mia.close()
  check('Mia’s tab closes', (await settled(() => tabs(mia.page), (t) => !t.length)).length === 0)
  check('Tom and Lee go on', (await tom.live()) && (await lee.live()))
  await lee.type('Lee alone.')
  await tom.type('Tom alone.')
  check('and get each other’s changes', (await tom.has('Lee alone.')) && (await lee.has('Tom alone.')) && (await same(tom, lee)))
  check('with nothing to say about it', !(await tom.banner()) && !(await lee.banner()), JSON.stringify([await tom.banner(), await lee.banner()]))
  const said = await Promise.all([heard(tom), heard(lee)])
  check('but that Mia left', said.every((s) => s === 'Mia left'), JSON.stringify(said))
  await tom.page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  check('undo still takes back one’s own', (await settled(() => lee.text(), (t) => !t.includes('Tom alone.'))).includes('Lee alone.'))
  await tom.type('Tom again.')

  // ── And opened again
  await open(mia.page, plan)
  await mia.ready()
  check('Mia has it back, with what they did', (await mia.live()) && (await mia.has('Lee alone.')) && (await mia.has('Tom again.')))
  const share = await settled(() => mia.share(), (s) => s?.role === 'host' && s.code)
  check('and is who shares it again, with a code', share.role === 'host' && !!share.code, JSON.stringify(share))
  check('and isn’t in the list of who was here', !(share.away ?? []).some((p) => p.name === 'Mia'), JSON.stringify(share.away))
  check('Tom and Lee came along', (await tom.live()) && (await lee.live()) && (await same(mia, tom, lee)))
  const back = await Promise.all([heard(tom), heard(lee)])
  check('and only heard that Mia joined', back.every((s) => s === 'Mia joined'), JSON.stringify(back))
  await mia.type('Mia is back.')
  check('and hear from her', (await tom.has('Mia is back.')) && (await lee.has('Mia is back.')))
  const saved = await mia.page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  check('her file saves without a question', saved && !(await tabs(mia.page))[0].dirty && (await mia.page.locator('.dialog').count()) === 0)

  // ── The stand-in leaves too
  await leaves(mia, tom)
  await tom.type('Tom has it.')
  await lee.has('Tom has it.')
  check('when Tom leaves as well, Lee has it', await leaves(tom, lee))
  await lee.type('Lee has it.')
  await open(mia.page, plan)
  await mia.ready()
  check('and Mia gets it from Lee, though it was Tom’s when she left', (await mia.live()) && (await mia.has('Tom has it.')) && (await mia.has('Lee has it.')), JSON.stringify([await mia.share(), await lee.share()]).slice(0, 900))

  // ── The same while Tom's Writan is off, who was the only one she knew had it
  await tom.page.getByText('Plan', { exact: true }).first().click()
  await tom.ready()
  await tom.live()
  await leaves(mia, lee)
  await leaves(lee, tom)
  await lee.page.getByText('Plan', { exact: true }).first().click()
  await lee.ready()
  await lee.live()
  await leaves(tom, lee)
  await lee.type('Lee has it once more.')
  await tom.stop()
  await open(mia.page, plan)
  await mia.ready()
  check('or from Lee while Tom’s Writan is off', (await mia.live()) && (await mia.has('Lee has it once more.')) && (await settled(() => mia.share(), (s) => s?.role === 'host')).role === 'host')
  await tom.start()

  // ── The stand-in leaves in the panel, which mustn't end it for the others
  await leaves(mia, lee)
  await tom.page.getByText('Plan', { exact: true }).first().click()
  await tom.ready()
  await tom.live()
  await lee.page.locator('.share-btn').click()
  await lee.page.locator('.share-stop').click()
  check('Lee leaves in the panel, and Tom has it', (await settled(() => tom.share(), (s) => !!s?.keeper && s.status === 'live'))?.keeper === 'Mia')
  check('Lee’s copy stays open', (await tabs(lee.page)).length === 1 && !(await lee.share()))
  await lee.close()
  if (await lee.page.locator('.dialog').count()) await lee.page.getByRole('button', { name: 'Don’t save' }).click()
  await tom.type('Lee left.')
  await open(mia.page, plan)
  await mia.ready()
  check('and Mia still gets it back', (await mia.live()) && (await mia.has('Lee left.')) && (await settled(() => mia.share(), (s) => s?.role === 'host')).role === 'host')
  await tom.close()
  check('Lee is let in again', await lee.join('Lee'))

  // ── The stand-in's Writan stops dead
  await leaves(mia, lee)
  await lee.type('Before it stopped.')
  await mia.page.waitForTimeout(300)
  await lee.stop()
  await open(mia.page, plan)
  await mia.ready()
  check('while nobody can reach who has it, Mia sees her document as she left it, and isn’t its host', (await mia.has('Lee has it.')) && (await settled(() => mia.share(), (s) => s?.role === 'guest' && s.status === 'connecting')).role === 'guest', JSON.stringify([await mia.share(), await mia.text()]).slice(0, 700))
  const says = await settled(() => mia.banner(), (t) => t.includes('Lee went on'))
  check('and a bar says so', says.includes('Lee went on with this document, and can’t be reached now.'), says)
  await mia.type('Mia meanwhile.')
  await lee.start()
  // It can come back by itself.
  if (!(await settled(() => tabs(lee.page), (t) => t.length, 1500)).length) await lee.page.getByText('Plan', { exact: true }).first().click()
  await lee.ready()
  check('once it’s open there again, she has it back with everything', (await mia.live()) && (await mia.has('Before it stopped.')) && (await mia.has('Mia meanwhile.')) && (await settled(() => mia.share(), (s) => s.role === 'host')).role === 'host')
  check('and so has Lee', (await lee.has('Mia meanwhile.')) && (await same(mia, lee)))

  // ── Tom closes it in the moment it arrives, before Tom's own copy is back in it
  check('Tom is let in again', await tom.join('Tom'))
  await tom.page.evaluate(() => {
    const { useCollab } = window.__collab
    const stop = useCollab.subscribe((s) => {
      if (!Object.values(s).some((share) => share.keeper)) return
      stop()
      void window.__workspace.useWorkspace.getState().closeTab()
    })
  })
  check('it goes on to Lee', await leaves(mia, lee))
  check('and Tom did have it for a moment', !(await tabs(tom.page)).length)
  await lee.type('Lee at last.')
  await open(mia.page, plan)
  await mia.ready()
  check('and Mia gets it back', (await mia.live()) && (await mia.has('Lee at last.')) && (await settled(() => mia.share(), (s) => s.role === 'host')).role === 'host')

  // ── Quitting waits until someone else has it, and no longer
  await leaves(mia, lee)
  await tom.page.getByText('Plan', { exact: true }).first().click()
  await tom.ready()
  check('Tom comes back to it at Lee’s', await tom.live())
  const took = await lee.page.evaluate(async () => {
    const began = performance.now()
    await window.__workspace.collabHooks.handOver()
    return performance.now() - began
  })
  check('Lee’s Writan can quit as soon as Tom has it', took < 3000 && (await settled(() => tom.share(), (s) => !!s?.keeper))?.keeper === 'Mia', `${Math.round(took)} ms`)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
  if (process.env.SHOTS) for (const [i, p] of people.entries()) await p.page.screenshot({ path: `${process.env.SHOTS}/h${i}.png` })
}
await Promise.all([tom, lee].map((p) => p.browser.close()))
await done(mia.browser, people.flatMap((p) => p.logs).filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
