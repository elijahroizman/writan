// Whoever has a shared document is gone without a word: a crash, a dead battery, no network. When more than half of those who
// were in it lost them, they go on without them after a minute, and everything comes together again later.
//
// Every page has a relay and files of its own (`appsTogether` in harness.mjs). Build the relay first:
//   cd src-tauri && cargo build -p collab-relay
import { copyFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { appsTogether, check, done, open, settled, tabs } from './harness.mjs'

const { dir, people, cannot, counts, split, later } = await appsTogether('collab-going-on', 4)
const [mia, tom, lee, kim] = people
const MINUTE = 61
/** Everyone has the same, with each of `words` once. */
const all = async (who, words) => {
  const good = (texts) => texts.every((t) => t === texts[0]) && words.every((w) => texts[0].split(w).length === 2)
  // A line can end anywhere in them.
  const texts = await settled(() => Promise.all(who.map(async (p) => (await p.text()).replace(/\s+/g, ' '))), good, 20_000)
  if (!good(texts)) console.log(JSON.stringify(texts.map((t) => words.map((w) => t.split(w).length - 1))))
  return good(texts)
}
const hasIt = async (who, keeper) => {
  const has = (s) => (keeper ? s?.keeper === keeper : s?.role === 'host' && s.code) && s.status === 'live' && !s.message
  const share = await settled(() => who.share(), has, 20_000)
  if (!has(share)) console.log('doesn’t have it:', JSON.stringify(share && { ...share, peers: share.peers.length }))
  return has(share) ? share : {}
}
/** Nobody can go on before they know who counts, which takes a moment each time it goes from one to another. */
const everyoneCounts = (n) => settled(() => counts.filter((c) => c === n).length, (c) => c === n - 1, 10_000)
const reopen = async (who) => {
  await settled(() => tabs(who.page), (t) => t.length, 1500)
  if (!(await tabs(who.page)).length) await who.page.getByText('Plan', { exact: true }).first().click()
  await who.ready()
}
const listen = (who) =>
  who.page.evaluate(() => {
    window.__heard = []
    const { useArrivals } = window.__collab
    let last = Math.max(0, ...useArrivals.getState().map((a) => a.id))
    useArrivals.subscribe((all) => all.filter((a) => a.id > last).forEach((a) => ((last = a.id), window.__heard.push(`${a.peer.name} ${a.joined ? 'joined' : 'left'}`))))
  })
const heard = (who) => who.page.evaluate(() => window.__heard.splice(0).join())

try {
  const plan = join(dir, 'Plan.docx')
  copyFileSync(fileURLToPath(new URL('../samples/L1-layout-check.docx', import.meta.url)), plan)
  await open(mia.page, plan)
  await mia.ready()
  check('Mia shares, then Tom, Lee and Kim join', (await mia.shareIt('Mia')) && (await tom.join('Tom')) && (await lee.join('Lee')) && (await kim.join('Kim')))
  await tom.type('Everyone.')
  check('and all have it', await all(people, ['Everyone.']))

  // ── Mia's computer stops dead
  await everyoneCounts(4)
  await Promise.all([tom, lee].map(listen))
  await mia.stop()
  await Promise.all([tom.type('Tom offline.'), lee.type('Lee offline.')])
  await settled(() => tom.banner(), (t) => t.includes('Lost the connection to Mia'))
  check('Tom sees that Mia’s connection is gone', (await tom.banner()).includes('Keep editing'), await tom.banner())
  await tom.page.waitForTimeout(1500)
  check('and nobody goes on right away', (await tom.share()).status === 'connecting')
  await later(MINUTE)
  check('after a minute Tom has it for her', (await hasIt(tom, 'Mia')).keeper === 'Mia')
  check('Lee and Kim come along, and everything typed meanwhile is there', (await lee.live()) && (await kim.live()) && (await all([tom, lee, kim], ['Everyone.', 'Tom offline.', 'Lee offline.'])))
  check('with nothing to say about it', !(await tom.banner()) && !(await lee.banner()), JSON.stringify([await tom.banner(), await lee.banner()]))
  const said = await Promise.all([heard(tom), heard(lee)])
  check('but that Mia left', said.every((s) => s === 'Mia left'), JSON.stringify(said))

  // ── And is back
  await mia.start()
  // Crash recovery opens it.
  await settled(() => tabs(mia.page), (t) => t.length, 10_000)
  await mia.ready()
  check('Mia has it again once her Writan runs, in one tab', (await tabs(mia.page)).length === 1 && !!(await hasIt(mia)).code && (await all(people, ['Everyone.', 'Tom offline.', 'Lee offline.'])))

  // ── Mia has no network, and goes on typing
  await everyoneCounts(4)
  await mia.page.clock.install()
  await mia.page.clock.fastForward(2 * MINUTE * 1000)
  await split([[0], [1, 2, 3]])
  await Promise.all([mia.type('Mia alone.'), lee.type('Lee without her.')])
  await later(MINUTE)
  check('the others go on without her too', (await hasIt(tom, 'Mia')).keeper === 'Mia' && (await all([tom, lee, kim], ['Lee without her.'])))
  check('while she still has it for herself', (await mia.share()).role === 'host' && (await mia.has('Mia alone.')), JSON.stringify([(await mia.share()).role, (await mia.text()).slice(-200), (await tabs(mia.page)).map((t) => t.title)]))
  await split()
  const every = ['Everyone.', 'Tom offline.', 'Lee offline.', 'Mia alone.', 'Lee without her.']
  check('when her network is back, everyone has everything', await all(people, every))
  check('and she’s a guest in it at first', (await mia.share()).own === true && (await tom.share()).keeper === 'Mia', JSON.stringify(await mia.share()))
  await mia.page.clock.fastForward(MINUTE * 1000)
  check('and has it again once her connection lasts', !!(await hasIt(mia)).code && (await tom.live()) && (await all(people, every)))
  const saved = await mia.page.evaluate(() => window.__workspace.useWorkspace.getState().save())
  check('her file saves without a question', saved && !(await tabs(mia.page))[0].dirty && (await mia.page.locator('.dialog').count()) === 0)

  // ── Two and two
  await everyoneCounts(4)
  await split([[0, 1], [2, 3]])
  await Promise.all([tom.type('Tom with Mia.'), lee.type('Lee with Kim.')])
  await later(MINUTE)
  await lee.page.waitForTimeout(3000)
  check('half of them isn’t enough to go on', (await lee.share()).status === 'connecting' && (await kim.share()).status === 'connecting')
  check('and says so', (await lee.banner()).includes('Lost the connection to Mia'), await lee.banner())
  await split()
  every.push('Tom with Mia.', 'Lee with Kim.')
  check('but all of it goes when they’re back', await all(people, every))

  // ── Whoever has it for her is gone
  await mia.close()
  await hasIt(tom, 'Mia')
  await lee.type('While she’s away.')
  await tom.has('While she’s away.')
  await tom.stop()
  await open(mia.page, plan)
  await mia.ready()
  check('Mia opens it while Tom’s computer is off', (await settled(() => mia.banner(), (t) => t.includes('Tom went on'))).includes('can’t be reached now'), await mia.banner())
  await mia.type('Mia waits.')
  await later(MINUTE)
  every.push('While she’s away.', 'Mia waits.')
  check('after a minute she has it again without him', !!(await hasIt(mia)).code && (await all([mia, lee, kim], every)))
  await tom.start()
  await reopen(tom)
  check('and Tom comes back to her', (await tom.live()) && (await all(people, every)))

  // ── What Tom did by himself, and closed
  await Promise.all([lee.close(), kim.close()])
  await mia.close()
  await hasIt(tom, 'Mia')
  await tom.type('Tom by himself.')
  await tom.close()
  await settled(() => tabs(tom.page), (t) => !t.some((tab) => tab.title === 'Plan'))
  await tom.stop()
  await open(mia.page, plan)
  await mia.ready()
  await settled(() => mia.banner(), (t) => t.includes('can’t be reached now'))
  await later(MINUTE)
  check('Mia goes on without what Tom did', !!(await hasIt(mia)).code && !(await mia.text()).includes('Tom by himself.'))
  await mia.type('Mia went on.')
  await tom.start()
  await tom.page.evaluate(() => window.__workspace.useWorkspace.subscribe((s, b) => s.activeId !== b.activeId && console.warn('ACT', b.activeId, '→', s.activeId, new Error().stack.split('\n').slice(2, 9).map((l) => l.trim().slice(0, 90)).join(' | '))))
  every.push('Tom by himself.', 'Mia went on.')
  await settled(() => tabs(tom.page), (t) => t.some((tab) => tab.title === 'Plan'))
  const front = await settled(() => tom.share(), (s) => !s)
  check('once his Writan runs it opens by itself, behind what he has in front', (await tabs(tom.page)).length === 1 && !front, JSON.stringify([(await tabs(tom.page)).map((t) => t.title), front?.status]))
  await tom.page.getByRole('tab', { name: 'Plan' }).click()
  check('and brings that', await all([mia, tom], every), JSON.stringify([(await tabs(tom.page)).map((t) => t.title), await tom.share()]).slice(0, 700))

  // ── Tom has it, and Mia can't get it back
  await mia.close()
  await hasIt(tom, 'Mia')
  cannot.add(0)
  await open(mia.page, plan)
  await mia.ready()
  check('Mia can’t have it back yet', await settled(() => mia.share(), (s) => s?.own && s.status === 'live').then((s) => s?.own === true))
  for (let n = 0; n < 3; n++) {
    await later(MINUTE)
    // One after another, as it would seem to have slept otherwise. She goes on typing.
    await mia.type(`Mia ${['one', 'two', 'three'][n]}.`)
    await mia.page.waitForTimeout(1500)
  }
  every.push('Mia one.', 'Mia two.', 'Mia three.')
  check('after three minutes she has it anyway', !!(await hasIt(mia)).code)
  check('with everyone still in it, and everything there', (await tom.live()) && (await all([mia, tom], every)) && (await tabs(mia.page)).length === 1)
} catch (err) {
  check('the test ran to its end', false, String(err?.stack ?? err))
}
await Promise.all([tom, lee, kim].map((p) => p.browser.close()))
await done(mia.browser, people.flatMap((p) => p.logs).filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
