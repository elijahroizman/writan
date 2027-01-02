// The slide list while someone else changes the presentation: its menus and drags act on the slides they were
// started on, wherever those are by then, and skip one that's gone.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
import { check, done, giveName, launch, settled, start, startRelay } from './harness.mjs'

const relay = await startRelay()
const [a, b] = [await launch({ tauri: false, viewport: { width: 1400, height: 1100 } }), await launch({ tauri: false })]
const logs = []
for (const [name, { page }] of Object.entries({ a, b })) {
  await relay.share(page)
  page.on('pageerror', (e) => logs.push(`[pageerror ${name}] ${e.message}`))
}
const run = (page, ...commands) => page.evaluate((all) => all.forEach((c) => window.__slides.run(c)), commands)
/** The slides by their notes, with a - before a hidden one, and the sections. */
const deck = (page) =>
  page.evaluate(() => {
    const e = window.__slides
    let at = 0
    const names = e.slides.map((s) => (s.hidden ? '-' : '') + (s.notes || '?'))
    return e.sections.length ? e.sections.map((s) => `${s.name}: ${names.slice(at, (at += s.count)).join(' ')}`.trim()).join(' | ') : names.join(' ')
  })
const both = () => settled(async () => [await deck(a.page), await deck(b.page)], ([x, y]) => x === y)

try {
  await start(a.page)
  await start(b.page)
  await a.page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await a.page.waitForFunction(() => window.__slides?.slides?.length === 2)

  const slide = (n) => a.page.locator('.slide-item').nth(n - 1)
  const middle = async (place, y = 0.5) => {
    const box = await place.boundingBox()
    return [box.x + box.width / 2, box.y + box.height * y]
  }
  const drag = (from, to, y) => async () => {
    await a.page.mouse.move(...(await middle(from)))
    await a.page.mouse.down()
    await a.page.mouse.move(...(await middle(to, y)), { steps: 5 })
  }
  const drop = () => a.page.mouse.up()
  await run(a.page, { cmd: 'duplicateSlides', indexes: [1] })
  // The deck draws again once its fonts are in.
  await slide(3).waitFor()
  await a.page.waitForTimeout(1000)
  // Leaving the notes saves them, which gives a new slide its name in the file.
  await a.page.getByRole('textbox', { name: 'Speaker notes' }).fill('typed')
  await drag(slide(3), slide(2), 0.2)()
  await drop()
  check('not shared, a new slide is dragged right after its first notes', (await deck(a.page)) === '? typed ?', await deck(a.page))

  await run(a.page, { cmd: 'duplicateSlides', indexes: [1] }, { cmd: 'duplicateSlides', indexes: [1] })
  await run(a.page, ...[1, 2, 3, 4, 5].map((n) => ({ cmd: 'notes', index: n - 1, text: `s${n}` })))
  // Opened as it is now, so that undoing a scene below can't go on to any of that.
  await a.page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    window.__was = window.__slides
    ws.reloadBytes(ws.activeId, window.__slides.save(), true)
  })
  await a.page.waitForFunction(() => window.__slides !== window.__was && window.__slides?.slides?.length === 5)
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await giveName(a.page, 'Ada')
  const invite = a.page.getByLabel('Invite link', { exact: true })
  await invite.waitFor()
  await a.page.waitForFunction(() => document.querySelector('.share-panel h2')?.textContent === 'Shared on your network')
  const link = await invite.inputValue()
  await a.page.keyboard.press('Escape')
  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(link)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await b.page.waitForFunction(() => window.__slides?.slides?.length === 5)

  const menu = (n) => async () => {
    await slide(n).click()
    await slide(n).click({ button: 'right' })
  }
  const several = async () => {
    await slide(2).click()
    await slide(3).click({ modifiers: ['Shift'] })
    await slide(2).click({ button: 'right' })
  }
  const heading = (n) => a.page.locator('.slide-section').nth(n - 1)
  const pick = (name) => () => a.page.getByRole('menuitem', { name, exact: true }).click()
  const added = [{ cmd: 'addSlide', after: 0, layout: null }, { cmd: 'notes', index: 1, text: 'new' }]
  const gone = [{ cmd: 'deleteSlides', indexes: [1] }]

  /** Ada starts something, Bo changes the presentation meanwhile, and she finishes it. Then both undo, unless it `stays`. */
  const scene = async (what, begin, meanwhile, finish, want, stays = false) => {
    const base = await both()
    await begin()
    await run(b.page, ...meanwhile)
    await settled(both, ([x]) => x !== base[0])
    await finish()
    const now = await settled(both, ([x]) => x === want)
    check(what, now[0] === want && now[1] === want, JSON.stringify(now))
    if (stays) return
    // Back as it was, whatever each did.
    for (const { page } of [a, b]) {
      await page.keyboard.press('Escape')
      for (let i = 0; i < 6 && (await both())[0] !== base[0]; i++) await run(page, { cmd: 'undo' })
    }
    const after = await settled(both, ([x]) => x === base[0])
    if (after[0] !== base[0]) throw new Error(`Not back to ${base[0]}: ${after[0]}`)
  }

  await scene('Delete takes out the slide the menu is for', menu(3), added, pick('Delete slide'), 's1 new s2 s4 s5')
  await scene('Duplicate copies it', menu(3), added, pick('Duplicate slide'), 's1 new s2 s3 s3 s4 s5')
  await scene('Hide hides it', menu(3), added, pick('Hide in slideshow'), 's1 new s2 -s3 s4 s5')
  await scene('Hide leaves one hidden that someone else hid', menu(3), [{ cmd: 'toggleHidden', indexes: [2] }], pick('Hide in slideshow'), 's1 s2 -s3 s4 s5')
  await scene('Move up moves it', menu(3), added, pick('Move up'), 's1 new s3 s2 s4 s5')
  await scene('Move down moves it', menu(3), added, pick('Move down'), 's1 new s2 s4 s3 s5')
  await scene('Move up does nothing for one that’s first by then', menu(2), [{ cmd: 'moveSlide', from: 1, to: 0 }], pick('Move up'), 's2 s1 s3 s4 s5')
  await scene('Add section starts it there', menu(3), added, pick('Add section'), 'Default Section: s1 new s2 | Untitled Section: s3 s4 s5')
  await scene(
    'New slide after goes after it, however long the layouts are open',
    async () => {
      await menu(3)()
      await pick('New slide after')()
    },
    added,
    () => a.page.getByRole('menuitem').first().click(),
    's1 new s2 s3 ? s4 s5',
  )
  await scene('one that’s gone is skipped, not the one in its place', menu(2), gone, pick('Delete slide'), 's1 s3 s4 s5')
  await scene(
    'nor does a new slide go after another one',
    async () => {
      await menu(2)()
      await pick('New slide after')()
    },
    gone,
    () => a.page.getByRole('menuitem').first().click(),
    's1 s3 s4 s5',
  )
  await menu(4)()
  await pick(/^Copy/)()
  await scene('nor a pasted one', menu(2), gone, pick(/^Paste/), 's1 s3 s4 s5')
  await scene('of several, the ones that are left go', several, gone, pick('Delete 2 slides'), 's1 s4 s5')
  await scene('several are duplicated where they are', several, added, pick('Duplicate 2 slides'), 's1 new s2 s3 s2 s3 s4 s5')
  await scene('several are hidden where they are', several, added, pick('Hide in slideshow'), 's1 new -s2 -s3 s4 s5')

  await scene('a drag moves the slide it took, to where it was dropped', drag(slide(4), slide(3), 0.2), added, drop, 's1 new s2 s4 s3 s5')
  await scene('also downwards', drag(slide(2), slide(4), 0.9), added, drop, 's1 new s3 s4 s2 s5')
  await scene('a dragged slide that’s gone moves nothing', drag(slide(2), slide(4), 0.9), gone, drop, 's1 s3 s4 s5')

  // Sections, by their headings.
  await run(a.page, { cmd: 'addSection', index: 2, name: 'Two' }, { cmd: 'addSection', index: 4, name: 'Three' })
  const base = 'Default Section: s1 s2 | Two: s3 s4 | Three: s5'
  check('the sections to try', (await settled(both, ([x]) => x === base))[0] === base, JSON.stringify(await both()))
  const right = (n) => () => heading(n).click({ button: 'right' })
  const first = await a.page.evaluate(() => window.__slides.sections[0].id)
  await scene('Move down moves a section on from where it is', right(2), [{ cmd: 'moveSection', id: first, to: 2 }], pick('Move down'), 'Three: s5 | Two: s3 s4 | Default Section: s1 s2', true)
  const put = [{ cmd: 'addSlide', after: 1, layout: null }, { cmd: 'notes', index: 2, text: 'put' }, { cmd: 'moveSlide', from: 3, to: 0, section: await a.page.evaluate(() => window.__slides.sections[0].id) }]
  await scene('deleting a section and its slides takes one moved out since, and leaves one put in', right(2), put, pick('Delete section and 2 slides'), 'Three: s5 | Two: put | Default Section: s1 s2', true)
  await scene('a dragged section goes where it was dropped', drag(heading(3), heading(2), 0.1), added, drop, 'Three: s5 new | Default Section: s1 s2 | Two: put', true)
  await a.page.getByRole('button', { name: 'Hide Default Section' }).click()
  await scene('a slide dropped under a folded section goes in it, wherever that is', drag(slide(1), heading(2), 0.9), [{ cmd: 'moveSection', id: first, to: 2 }], drop, 'Three: new | Two: put | Default Section: s1 s2 s5', true)

  // Layouts have a list and a menu like it.
  const design = (page, cmd, name, more = {}) => page.evaluate(({ cmd, name, more }) => window.__slides.run({ cmd, index: window.__slides.designs.find((d) => d.name === name || (!name && d.master)).index, ...more }), { cmd, name, more })
  const names = (page) => page.evaluate(() => window.__slides.designs.filter((d) => !d.master).map((d) => d.name).join(' '))
  for (const { page } of [a, b]) await run(page, { cmd: 'editDesigns' })
  for (const name of ['L3', 'L2', 'L1']) {
    await design(a.page, 'addLayout', '', { copy: false })
    await a.page.evaluate((name) => window.__slides.run({ cmd: 'renameDesign', index: window.__slides.state.active, name }), name)
  }
  const made = await settled(() => names(b.page), (now) => now.includes('L1 L2 L3'))
  check('the layouts to try', made.includes('L1 L2 L3'), made)
  await a.page.getByRole('option', { name: 'L2', exact: true }).click({ button: 'right' })
  await design(b.page, 'deleteLayout', 'L1')
  await settled(() => names(a.page), (now) => !now.includes('L1'))
  await pick('Delete layout')()
  const left = await settled(() => names(a.page), (now) => !now.includes('L2'))
  check('Delete takes out the layout the menu is for', left.includes('L3') && !left.includes('L2'), left)
} catch (error) {
  check('the run finished', false, error.stack)
} finally {
  await b.browser.close()
  await done(a.browser, [...logs, ...a.logs, ...b.logs])
}
