// Home's Recent list shows an open folder once, not each file opened from it (state/workspace.ts
// `addRecents`). Its files stay in the type filters and in ⌘K, and go when the folder is removed.
import { launch, start, open, check, done } from './harness.mjs'

const init = () => {
  localStorage.getItem('workspace.settings') || localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false } }))
  const real = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'list_dir' || cmd === 'walk_dir') return []
    if (cmd === 'read_file' && args.path.endsWith('.md')) return new TextEncoder().encode(`# ${args.path}\n`).buffer
    if (cmd === 'path_info') return { exists: true, isDir: !args.path.endsWith('.md'), size: 1, modifiedMs: 1 }
    return real(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch({ init })
page.setDefaultTimeout(5000)
const home = () => page.evaluate(() => window.__workspace.useWorkspace.getState().activate('home'))
const cards = async () => (await page.locator('.recent-name').allTextContents()).join()
const filter = (name) => page.locator('.home-recents-header').getByRole('tab', { name, exact: true }).click()
const closeFolder = () => page.evaluate(() => window.__fake.emit('menu', 'close-folder'))
const closeTabs = () => page.evaluate(() => window.__workspace.useWorkspace.getState().closeAll())

try {
  await start(page)
  await open(page, '/work/Before.md')
  await open(page, '/work')
  await open(page, ['/work/One.md', '/work/Deep/Two.md'])
  await open(page, '/workshop/Elsewhere.md')
  await home()
  check('a folder stands for the files opened from it, and only those', (await cards()) === 'Elsewhere.md,work,Before.md', await cards())
  await filter('Notes')
  check('a type filter still lists them', (await cards()) === 'Elsewhere.md,Two.md,One.md,Before.md', await cards())
  await filter('All')
  await open(page, '/work/Three.md')
  await home()
  check('opening another moves the folder to the front', (await cards()) === 'work,Elsewhere.md,Before.md', await cards())

  // Tabs come back at launch without their folder, which was closed.
  await closeFolder()
  await page.waitForFunction(() => !JSON.parse(localStorage.getItem('workspace.folder')).root)
  await page.reload()
  await page.waitForFunction(() => window.__workspace?.useWorkspace.getState().tabs.length === 5)
  await home()
  const after = (await cards()).split(',').sort().join()
  check('they stay in the folder after a restart', after === 'Before.md,Elsewhere.md,work', after)

  await closeTabs()
  await open(page, '/work/One.md')
  await home()
  check('a file opened again on its own is listed', (await cards()).split(',')[0] === 'One.md', await cards())

  await open(page, '/work')
  await open(page, Array.from({ length: 35 }, (_, i) => `/work/Many ${i}.md`))
  await home()
  const many = (await cards()).split(',').sort().join()
  check('going through a folder pushes no other file out', many === 'Before.md,Elsewhere.md,One.md,work', many)

  await page.getByRole('button', { name: 'More for work', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Remove from Recent' }).click()
  await filter('Notes')
  const left = (await cards()).split(',').sort().join()
  check('removing the folder removes its files', left === 'Before.md,Elsewhere.md,One.md', left)
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
