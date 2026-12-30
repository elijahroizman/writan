// Handing over (collab-handover.mjs) a document that has no file: the next launch offers it, and it comes back
// from whoever has it meanwhile. And one nobody can have, which pauses.
import { appsTogether, check, done, settled, tabs } from './harness.mjs'

const { people } = await appsTogether('collab-handover-unsaved', 2)
const [mia, tom] = people

try {
  await mia.page.getByRole('button', { name: /New document/ }).first().click()
  await mia.ready()
  await mia.type('Never saved.')
  check('Mia shares a document without a file, and Tom joins', (await mia.shareIt('Mia')) && (await tom.join('Tom')) && (await tom.has('Never saved.')))
  const closed = async () => {
    void mia.close()
    await mia.page.getByRole('button', { name: 'Don’t Save' }).click()
    await settled(() => tabs(mia.page), (t) => !t.length)
  }
  await closed()
  check('Tom has it when she closes it without saving', await tom.live())
  await tom.type('Tom alone.')
  await mia.restart()
  await mia.page.getByText('Go on sharing').waitFor()
  await mia.page.getByRole('button', { name: 'Open', exact: true }).click()
  await mia.ready()
  check('the next launch offers it, and she gets it back from him', (await mia.live()) && (await mia.has('Tom alone.')) && (await settled(() => mia.share(), (s) => s.role === 'host')).role === 'host')
  check('Tom came along', (await tom.live()) && !(await tom.share()).peers.find((p) => p.host)?.agent)

  // Tom's computer can't keep a copy, so it can't have the session either.
  await tom.command('stand_down', { session: 'none' })
  await tom.page.evaluate(() => {
    const { invoke } = window.__TAURI_INTERNALS__
    window.__TAURI_INTERNALS__.invoke = (cmd, ...rest) => (cmd === 'collab_stand_in' ? Promise.reject('no room') : invoke(cmd, ...rest))
  })
  await closed()
  check('when nobody can have it, it pauses', (await settled(() => tom.banner(), (t) => t.includes('closed the document'))).includes('Mia closed the document'))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
  if (process.env.SHOTS) for (const [i, p] of people.entries()) await p.page.screenshot({ path: `${process.env.SHOTS}/u${i}.png` })
}
await tom.browser.close()
await done(mia.browser, people.flatMap((p) => p.logs).filter((l) => !/ERR_CONNECTION_REFUSED|WebSocket/.test(l)))
