// Rename… on a tab and on Home's cards: the file gets the name, and everything that knew the old one
// follows. Nothing is saved under the old name again, and no other file is replaced.
// SHOTS=dir saves screenshots.
import { launch, start, open, check, done, settled, shot, tabs } from './harness.mjs'

const init = () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1, kinds: {} } }))
const { browser, page, logs } = await launch({ init })
const files = () => page.evaluate(() => [...window.__fake.files.keys()].sort().join())
const text = (path) => page.evaluate((p) => new TextDecoder().decode(window.__fake.files.get(p)), path)
const recents = () => page.evaluate(() => window.__workspace.useWorkspace.getState().recents.map((r) => r.path).join())
const dialog = page.getByRole('dialog', { name: /^Rename / })
const item = page.getByRole('menuitem', { name: 'Rename…' })
const tabMenu = async (name) => {
  await page.getByRole('tab', { name }).click({ button: 'right' })
}
const to = async (name) => {
  await dialog.waitFor()
  await page.keyboard.type(name)
  await page.keyboard.press('Enter')
}

try {
  await start(page)
  await page.evaluate(() => {
    for (const [path, words] of [['/work/One.txt', 'One'], ['/work/Taken.txt', 'Taken'], ['/work/Two.txt', 'Two']]) window.__fake.files.set(path, new TextEncoder().encode(words))
  })
  await open(page, ['/work/Two.txt'])
  await open(page, ['/work/One.txt'])
  await page.locator('.cm-content').last().waitFor()

  // The tab's menu
  await tabMenu('One')
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/rename-menu.png`)
  await item.click()
  await dialog.waitFor()
  check('the box has the name without its extension, selected', await dialog.getByLabel('Name').evaluate((i) => i.value === 'One' && i.selectionStart === 0 && i.selectionEnd === 3))
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/rename.png`)
  await to('Taken')
  await dialog.getByRole('alert').waitFor()
  if (process.env.SHOTS) await shot(page, `${process.env.SHOTS}/rename-taken.png`)
  check('a name another file has is refused, and that file stays', (await dialog.getByRole('alert').innerText()).includes('already a file') && (await text('/work/Taken.txt')) === 'Taken')
  await dialog.getByLabel('Name').fill('Plan.txt')
  await page.keyboard.press('Enter')
  await dialog.waitFor({ state: 'hidden' })
  check('the file has its new name, with one extension', (await files()) === '/work/Plan.txt,/work/Taken.txt,/work/Two.txt', await files())
  const tab = (await tabs(page)).find((t) => t.path === '/work/Plan.txt')
  check('the tab and Recent follow', tab?.title === 'Plan' && (await recents()) === '/work/Plan.txt,/work/Two.txt', `${JSON.stringify(tab)} ${await recents()}`)

  // Typing while the file moves: the autosave waits, and goes to the new name.
  await page.evaluate(() => (window.__fake.renameDelay = 2500))
  const moving = page.evaluate(() => window.__workspace.useWorkspace.getState().rename({ path: '/work/Plan.txt' }, 'Final'))
  await page.locator('.cm-content').last().click()
  await page.keyboard.type('Typed meanwhile ')
  await moving
  const saved = await settled(() => text('/work/Final.txt').catch(() => ''), (t) => t.includes('Typed meanwhile'))
  check('what’s typed meanwhile is saved under the new name', saved.includes('Typed meanwhile') && (await files()) === '/work/Final.txt,/work/Taken.txt,/work/Two.txt', await files())
  check('without a question', (await page.locator('.dialog').count()) === 0)
  await page.evaluate(() => (window.__fake.renameDelay = 0))

  // A card on Home, of a file that's open and one that isn't
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    void ws.closeTab(ws.tabs.find((t) => t.path === '/work/Two.txt').id)
    ws.activate('home')
  })
  for (const [card, name] of [['Two.txt', 'Second'], ['Final.txt', 'First']]) {
    await page.locator('.recent-card', { hasText: card }).click({ button: 'right' })
    if (process.env.SHOTS && name === 'Second') await shot(page, `${process.env.SHOTS}/rename-home.png`)
    await item.click()
    await to(name)
    await dialog.waitFor({ state: 'hidden' })
  }
  check('files are renamed from Home', (await files()) === '/work/First.txt,/work/Second.txt,/work/Taken.txt', await files())
  check('their cards stay in place', (await page.locator('.recent-name').allTextContents()).join() === 'First.txt,Second.txt', (await page.locator('.recent-name').allTextContents()).join())
  check('and so does the open one’s tab', (await tabs(page)).map((t) => t.path).join() === '/work/First.txt')

  // One without a file yet
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('txt'))
  await tabMenu('Untitled Text')
  await item.click()
  await to('Groceries')
  await dialog.waitFor({ state: 'hidden' })
  check('a tab without a file takes the name', (await tabs(page)).some((t) => t.title === 'Groceries' && !t.path))
} catch (err) {
  check('ran to the end', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
