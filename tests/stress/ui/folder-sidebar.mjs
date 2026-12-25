// The folder sidebar (src/components/Explorer.tsx, ExplorerRows.tsx), which draws only the rows near what's in view:
// folders inside folders, scrolling, the keyboard, refreshing, searching, and what screen readers are told.
import { launch, start, check, done } from './harness.mjs'

const init = () => {
  localStorage.getItem('workspace.folder') || localStorage.setItem('workspace.folder', JSON.stringify({ root: '/work', visible: true, expanded: [], recent: [] }))
  const doc = (dir, name) => ({ name, path: `${dir}/${name}`, isDir: false })
  const folder = (dir, name) => ({ name, path: `${dir}/${name}`, isDir: true })
  const many = (dir, n, word) => Array.from({ length: n }, (_, i) => doc(dir, `${word} ${String(i + 1).padStart(4, '0')}.md`))
  const disk = (window.__disk = {
    '/work': [folder('/work', 'Archive'), folder('/work', 'Locked'), folder('/work', 'Reports'), ...many('/work', 1500, 'Note'), doc('/work', 'data.bin')],
    '/work/Archive': many('/work/Archive', 40, 'Old'),
    '/work/Reports': [folder('/work/Reports', '2026'), ...many('/work/Reports', 3, 'Report')],
    '/work/Reports/2026': many('/work/Reports/2026', 300, 'Week'),
    // Team 100 and Team 400 can't be read.
    '/teams': Array.from({ length: 400 }, (_, i) => folder('/teams', `Team ${String(i + 1).padStart(3, '0')}`)),
  })
  const real = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    if (cmd === 'list_dir') {
      if (window.__slow) await new Promise((r) => setTimeout(r, window.__slow))
      if (!disk[args.path]) throw 'Permission denied'
      return structuredClone(disk[args.path])
    }
    if (cmd === 'walk_dir') return Object.values(disk).flat().filter((e) => e.name.endsWith('.md')).map((e) => e.path)
    if (cmd === 'read_file' && args.path.startsWith('/work/')) return new TextEncoder().encode(`# ${args.path}\n`).buffer
    if (cmd === 'path_info' && /^\/(work|teams)/.test(args.path)) return { exists: true, isDir: !!disk[args.path], size: 1, modifiedMs: 1 }
    return real(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch({ init })
page.setDefaultTimeout(5000)
const tree = page.locator('.explorer-tree')
const row = (name) => tree.getByRole('treeitem', { name, exact: true })
const frames = () => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
const drawn = () => tree.getByRole('treeitem').count()
const scrollTo = async (top) => {
  await tree.evaluate((el, top) => (el.scrollTop = top === 'end' ? el.scrollHeight : top), top)
  await frames()
}
/** The rows in view, from the top, with where each one is on screen. */
const inView = () =>
  tree.evaluate((el) => {
    const box = el.getBoundingClientRect()
    return [...el.children].map((r) => ({ name: r.textContent, r: r.getBoundingClientRect() })).filter(({ r }) => r.bottom > box.top + 1 && r.top < box.bottom - 1).map(({ name, r }) => ({ name, top: Math.round((r.top - box.top) * 10) / 10, height: r.height }))
  })
/** The view is full of rows that touch or have a pixel between them. */
const full = (rows, height) => rows[0].top <= 2 && rows.at(-1).top + rows.at(-1).height >= height - 1 && rows.every((r, i) => !i || r.top - rows[i - 1].top - rows[i - 1].height <= 1.1)
const place = (name) => row(name).evaluate((el) => ['level', 'posinset', 'setsize', 'expanded'].map((a) => el.getAttribute(`aria-${a}`)).join())
const openFolder = (path) => page.evaluate((path) => { window.__fake.picked = path; window.__fake.emit('menu', 'open-folder') }, path)
const focused = () => page.evaluate(() => document.activeElement?.querySelector('.explorer-name')?.textContent ?? document.activeElement?.tagName)

try {
  await start(page)
  await row('Note 0001.md').waitFor()
  const height = await tree.evaluate((el) => el.clientHeight)
  check('a folder of 1,500 files draws only the rows near what’s in view', (await drawn()) < 60, `${await drawn()} rows`)
  check('and scrolls as if all were there', (await tree.evaluate((el) => el.scrollHeight)) === 1503 * 31 - 1, String(await tree.evaluate((el) => el.scrollHeight)))
  check('files that Writan doesn’t open are left out', !(await tree.textContent()).includes('data.bin'))

  // Folders in folders.
  await row('Reports').click()
  await row('2026').click()
  await row('Week 0001.md').waitFor()
  check('a screen reader hears where each row is', (await place('Reports')) === '1,3,1503,true' && (await place('2026')) === '2,1,4,true' && (await place('Week 0002.md')) === '3,2,300,', [await place('Reports'), await place('2026'), await place('Week 0002.md')].join(' | '))
  const lefts = await Promise.all(['Reports', '2026', 'Week 0001.md'].map((n) => row(n).evaluate((el) => parseFloat(getComputedStyle(el).paddingLeft))))
  check('each level is indented', lefts.join() === '8,24,58', lefts.join())
  await row('Locked').click()
  await tree.getByText('Couldn’t open this folder.').waitFor()
  await row('Locked').click()
  check('a folder that can’t be read says so', (await tree.getByText('Couldn’t open this folder.').count()) === 0)

  // Scrolling, by the wheel and in jumps.
  let gaps = 0
  await tree.hover()
  for (let i = 0; i < 20; i++) {
    await page.mouse.wheel(0, 400)
    await frames()
    if (!full(await inView(), height)) gaps++
  }
  check('scrolling leaves no gaps', gaps === 0 && (await tree.evaluate((el) => el.scrollTop)) > 4000, `${gaps} gaps, at ${await tree.evaluate((el) => el.scrollTop)}`)
  const missing = []
  for (const top of [20000, 5000, 'end', 0, 9000]) {
    await scrollTo(top)
    const rows = await inView()
    if (!full(rows, height)) missing.push(`${top}: ${rows.length} rows, ${rows[0]?.top} to ${rows.at(-1)?.top}`)
  }
  check('nor does jumping', !missing.length, missing.join(' | '))
  await scrollTo('end')
  check('the last file is at the end', (await inView()).at(-1).name === 'Note 1500.md' && (await drawn()) < 60)
  await row('Note 1495.md').click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.some((t) => t.path === '/work/Note 1495.md'))
  check('a file far down opens, and is marked', /\bactive\b/.test(await row('Note 1495.md').getAttribute('class')))

  // What's in view stays there when the folder is read again with more in it, and when a folder above closes.
  await scrollTo(20000)
  const before = await inView()
  await page.evaluate(() => {
    window.__disk['/work'].splice(3, 0, ...Array.from({ length: 5 }, (_, i) => ({ name: `Added ${i}.md`, path: `/work/Added ${i}.md`, isDir: false })))
    window.__slow = 100
  })
  await page.getByRole('button', { name: 'Folder options' }).click()
  await page.getByRole('menuitem', { name: 'Refresh' }).click()
  await page.waitForFunction(() => document.querySelector('.explorer-tree [aria-level="1"]').getAttribute('aria-setsize') === '1508')
  await frames()
  check('a refresh leaves what’s in view where it is', JSON.stringify(await inView()) === JSON.stringify(before), `${before[0].name} at ${before[0].top}, then ${(await inView())[0].name} at ${(await inView())[0].top}`)
  await page.evaluate(() => { window.__slow = 0 })
  await page.getByRole('button', { name: 'Folder options' }).click()
  await page.getByRole('menuitem', { name: 'Collapse all folders' }).click()
  await page.waitForFunction(() => !document.querySelector('.explorer-tree [aria-expanded="true"]'))
  await frames()
  check('and so does closing the folders above', JSON.stringify(await inView()) === JSON.stringify(before), `${before[0].name} at ${before[0].top}, then ${(await inView())[0].name} at ${(await inView())[0].top}`)

  // The keyboard goes through every row, drawn or not.
  await scrollTo(20000)
  await page.getByPlaceholder('Find a file').focus()
  await page.keyboard.press('Tab')
  check('Tab goes in at the first row', (await focused()) === 'Archive', await focused())
  const names = []
  for (let i = 0; i < 60; i++) {
    await page.keyboard.press('Tab')
    names.push(await focused())
  }
  const expected = ['Locked', 'Reports', ...Array.from({ length: 5 }, (_, i) => `Added ${i}.md`), ...Array.from({ length: 53 }, (_, i) => `Note ${String(i + 1).padStart(4, '0')}.md`)]
  check('and then through each one', names.join() === expected.join(), names.at(-1))
  await frames()
  check('which scrolls along', (await inView()).some((r) => r.name === 'Note 0053.md'))
  await scrollTo(30000)
  check('the focused row keeps the focus when it scrolls away', (await focused()) === 'Note 0053.md', await focused())
  await page.keyboard.press('Shift+Tab')
  await frames()
  check('and Tab goes on from it', (await focused()) === 'Note 0052.md' && (await inView()).some((r) => r.name === 'Note 0052.md'), await focused())
  await row('Archive').focus()
  await page.keyboard.press('Enter')
  await row('Old 0001.md').waitFor()
  check('Enter opens a folder and keeps the focus', (await focused()) === 'Archive' && (await place('Archive')).endsWith('true'))
  await page.keyboard.press('Space')

  // Search.
  await page.getByPlaceholder('Find a file').fill('week')
  await row('Week 0001.md Reports/2026').waitFor()
  await scrollTo('end')
  const found = await inView()
  check('search finds files in closed folders, and draws only what’s near', (await place('Week 0001.md Reports/2026')) === '1,1,200,' && (await drawn()) < 60 && found.at(-1).name.endsWith('Reports/2026') && full(found, height), `${await drawn()} rows, last ${found.at(-1).name}`)
  await page.getByPlaceholder('Find a file').fill('nothing like it')
  await tree.getByText('No documents match “nothing like it”.').waitFor()
  await page.keyboard.press('Escape')
  await row('Note 0001.md').waitFor()
  check('Escape goes back to the folder', (await tree.evaluate((el) => el.scrollTop)) === 0)

  // A folder that was open in the list, opened on its own, starts at its top.
  await row('Reports').click()
  await row('2026').click()
  await row('Week 0001.md').waitFor()
  await scrollTo(20000)
  await openFolder('/work/Reports/2026')
  await page.waitForFunction(() => document.querySelector('.explorer-head .title').textContent === '2026')
  await page.waitForFunction(() => document.querySelector('.explorer-tree [aria-setsize="300"]'))
  await frames()
  check('another folder starts at its top', (await inView())[0].name === 'Week 0001.md', (await inView())[0].name)

  // Tab stops at the rows around a folder that can't be read, not at its note, wherever the list is scrolled.
  await openFolder('/teams')
  await row('Team 001').waitFor()
  await scrollTo(99 * 31)
  await row('Team 100').click()
  await tree.getByText('Couldn’t open this folder.').waitFor()
  await scrollTo('end')
  await row('Team 400').click()
  await page.waitForFunction(() => document.querySelector('.explorer-tree').lastElementChild.matches('.explorer-empty'))
  const from = async (name, key, away) => {
    await scrollTo(99 * 31)
    if (name) await row(name).focus()
    await scrollTo(away)
    await page.keyboard.press(key)
    await frames()
    return focused()
  }
  const past = [await from('Team 100', 'Tab', 8000), await from('Team 101', 'Shift+Tab', 8000)]
  check('Tab steps past the note of a folder that can’t be read', past.join() === 'Team 101,Team 100', past.join())
  await scrollTo('end')
  await row('Team 400').focus()
  await page.keyboard.press('Tab')
  const outside = await focused()
  const back = await from(null, 'Shift+Tab', 0)
  check('and goes back in at the last row when a note is under it', back === 'Team 400' && !/^Team/.test(outside), `${outside}, then ${back}`)

  // While its server is away, the trouble shows above the list, whose rows stay where they are.
  const tall = () => tree.evaluate((el) => el.scrollHeight)
  const allRows = await tall()
  await tree.evaluate((el) => el.insertAdjacentHTML('beforebegin', '<div class="server-trouble"></div>'))
  await scrollTo(0)
  check('a server that goes away leaves the list as tall as it was', (await tall()) === allRows, `${allRows}, then ${await tall()}`)
  await page.evaluate(() => document.querySelector('.server-trouble').remove())

  // A theme can zoom the page.
  for (const zoom of ['1.5', '0.75']) {
    await page.evaluate((zoom) => (document.documentElement.style.zoom = zoom), zoom)
    await scrollTo(0)
    const firsts = []
    for (let i = 1; i <= 40; i++) {
      await scrollTo(i * 31)
      firsts.push((await inView())[0].name)
    }
    check(`scrolling at ${zoom} zoom never jumps back`, firsts.every((n, i) => !i || n >= firsts[i - 1]) && firsts.at(-1) === 'Team 041' && (await tall()) === allRows, `${firsts.at(-1)}, ${allRows} then ${await tall()} tall`)
  }
  await page.evaluate(() => (document.documentElement.style.zoom = ''))

  // Focus mode hides the sidebar, which comes back as it was, scrolled past a folder that can't be read.
  await openFolder('/work')
  await row('Locked').click()
  await tree.getByText('Couldn’t open this folder.').waitFor()
  await scrollTo(20000)
  const shown = JSON.stringify(await inView())
  for (let i = 0; i < 3; i++) {
    await page.evaluate(() => (document.querySelector('.app').dataset.focus = 'true'))
    await frames()
    await page.evaluate(() => delete document.querySelector('.app').dataset.focus)
    await frames()
  }
  check('focus mode leaves what’s in view where it is', JSON.stringify(await inView()) === shown, `${JSON.parse(shown)[0].name} at ${JSON.parse(shown)[0].top}, then ${(await inView())[0].name} at ${(await inView())[0].top}`)
  check('without a warning from the browser', !logs.some((l) => l.includes('ResizeObserver')))

  // Bigger text, as a theme can set, and a taller window.
  await page.addStyleTag({ content: '.explorer-row { min-height: 44px }' })
  await frames()
  await scrollTo('end')
  check('taller rows leave no gaps', full(await inView(), height) && (await inView()).at(-1).name === 'Note 1500.md', JSON.stringify((await inView()).at(-1)))
  await page.setViewportSize({ width: 1400, height: 1400 })
  await scrollTo(9000)
  check('nor does a taller window', full(await inView(), await tree.evaluate((el) => el.clientHeight)))
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
