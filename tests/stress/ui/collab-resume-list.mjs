// A document in Shared with me opens at once from the copy kept on this computer, also while its host
// is away. Closing it, removing it from the list, two weeks and the end of sharing each lose nothing
// without asking.
//
// Both pages do what the app's do (`appPair` in harness.mjs). Build their relay first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { appPair, check, settled, tabs } from './harness.mjs'

const p = await appPair('collab-resume-list')
const { a, b } = p
const openAgain = async () => {
  await b.page.locator('.shared-row').first().click()
  await p.ready(b.page)
}
const noTabs = async () => (await settled(() => tabs(b.page), (t) => !t.length)).length === 0
/** Closes Bo's tab with something in it that Ada hasn't got. */
const closeAnyway = async () => {
  await p.close(b.page)
  await p.dialog('Close before Ada').getByRole('button', { name: 'Close', exact: true }).click()
  await noTabs()
}

try {
  const file = await p.begin('docx')
  await p.type(b.page, 'First.')
  await p.once('First.')

  // ── Closing the tab
  await p.hostCloses()
  await p.type(b.page, 'Closed.')
  await p.close(b.page)
  const closing = p.dialog('Close before Ada has your last changes?')
  await closing.waitFor()
  check('closing says when they go', (await closing.innerText()).includes('Writan keeps them. They go when you open “Plan” from Shared with me while Ada has it open.'), await closing.innerText())
  await p.pic('close')
  await closing.getByRole('button', { name: 'Close', exact: true }).click()
  check('and leaves it in the list', (await noTabs()) && p.list.length === 1)
  await openAgain()
  check('it opens from there though the host is away', (await p.has(b.page, 'Closed.')) && (await p.share(b.page)).status === 'connecting')
  check('and what they did arrives', (await p.hostOpens(file)) && (await p.once('Closed.')))
  check('then nothing of it waits on the disk', (await settled(p.unsent, (w) => w === false)) === false)
  await p.close(b.page)
  check('and closing asks nothing', (await noTabs()) && (await b.page.locator('.dialog').count()) === 0)
  await p.type(a.page, 'While Bo was gone.')
  await openAgain()
  check('it opens with what the host did meanwhile', (await p.live(b.page)) && (await p.once('While Bo was gone.')) && (await p.same()))
  await p.type(b.page, 'Back again.')
  check('and what they do next arrives', (await p.once('Back again.')) && (await p.same()))
  // Right away, before their computer has noted that it arrived.
  await p.type(b.page, 'Bye.')
  await p.has(a.page, 'Bye.')
  await p.close(b.page)
  await noTabs()
  check('closing right after a change leaves nothing waiting', (await settled(p.unsent, (w) => w === false)) === false)
  await openAgain()
  await p.live(b.page)

  // ── Removing it from the list
  await p.hostCloses()
  await p.type(b.page, 'Never sent.')
  await closeAnyway()
  await b.page.getByRole('button', { name: 'More for Plan' }).click()
  await b.page.getByRole('menuitem', { name: 'Remove from list' }).click()
  const removing = p.dialog('Remove “Plan” from the list?')
  await removing.waitFor()
  check('removing it asks, when there are changes only here', (await removing.innerText()).includes('Ada hasn’t got your last changes. If you remove it, they’re gone.'), await removing.innerText())
  await p.pic('remove')
  await removing.getByRole('button', { name: 'Cancel' }).click()
  check('Cancel keeps it', p.list.length === 1 && p.kept().length === 1)

  // ── The host has another version for a while
  await p.hostOpens(file)
  p.differ(true)
  await openAgain()
  check('with another version, they go on alone and their changes wait', await p.says(b.page, 'Ada has another version of Writan now. Keep editing: your changes go once you both have the same one.'), await p.banner(b.page))
  await p.pic('version')
  p.differ(false)
  await b.page.evaluate(() => window.__collabTest.reconnect(window.__workspace.useWorkspace.getState().activeId))
  check('and go when it’s the same again', (await p.live(b.page)) && (await p.once('Never sent.')))
  await p.hostCloses()
  await p.type(b.page, 'Not yet.')
  await closeAnyway()

  // ── Two weeks
  await b.page.evaluate(() => sessionStorage.setItem('days', '15'))
  const old = p.dialog('Delete your changes to “Plan”?')
  await p.again()
  await old.waitFor()
  await p.pic('old')
  await old.getByRole('button', { name: 'Keep' }).click()
  check('after two weeks it asks, and Keep keeps them', p.kept().length === 1)
  await p.again()
  await old.waitFor()
  await old.getByRole('button', { name: 'Open' }).click()
  await p.ready(b.page)
  check('Open opens it', await p.has(b.page, 'Not yet.'))
  await b.page.evaluate(() => sessionStorage.removeItem('days'))
  await closeAnyway()

  // ── The host stops sharing meanwhile
  await p.hostOpens(file)
  await a.page.getByRole('button', { name: 'Shared on your network' }).click()
  await a.page.getByRole('button', { name: 'Stop sharing' }).click()
  await settled(() => p.share(a.page), (s) => s?.role !== 'host')
  await openAgain()
  check('when sharing has stopped, their copy is their own', (await p.has(b.page, 'Not yet.')) && (await p.says(b.page, 'Sharing has stopped, and your last changes didn’t reach Ada. This copy is yours now; save a copy to keep them.')), await p.banner(b.page))
  await p.pic('stopped')
  const left = await settled(async () => [p.list.length, p.kept().length], ([l, k]) => !l && !k)
  check('it leaves the list, and nothing of it is kept there', left.join() === '0,0', left.join())
  await p.again({ crash: true })
  await p.ready(b.page)
  check('and a crash right then doesn’t lose it', await p.has(b.page, 'Not yet.'))
  await p.close(b.page)
  await b.page.getByRole('button', { name: 'Don’t Save' }).click()

  // ── Two weeks with nothing unsent
  await p.begin('docx', 'Agenda')
  await p.type(b.page, 'Sent.')
  await p.once('Sent.')
  await settled(p.unsent, (w) => w === false)
  await p.close(b.page)
  await noTabs()
  await b.page.evaluate(() => sessionStorage.setItem('days', '15'))
  await p.again()
  check('a copy with nothing of theirs goes by itself after two weeks', (await settled(async () => p.kept().length, (n) => !n)) === 0 && (await b.page.locator('.dialog').count()) === 0 && p.list.length === 1)
  await openAgain()
  check('and still opens from the host’s', (await p.live(b.page)) && (await p.has(b.page, 'Sent.')))
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await p.end()
