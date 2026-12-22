// Shared with me (src/components/SharedWithMe.tsx): Home lists the documents others let this person
// into, and one opens again without a code. Each answer its host can give has a sentence of its own.
//
// The app's Rust side is faked here; src-tauri/src/collab/shared.rs tests the list it keeps.
// SHOTS=dir saves screenshots, in light and dark.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { launch, start, check, done, giveName } from './harness.mjs'

const shots = process.env.SHOTS
const docx = readFileSync(fileURLToPath(new URL('../samples/L1-layout-check.docx', import.meta.url))).toString('base64')
const init = () => {
  const documents = [
    { id: 'h/plan', title: 'Launch plan', kind: 'docx', name: 'Sam' },
    { id: 'h/budget', title: 'Budget 2027', kind: 'xlsx', name: 'Sam' },
    { id: 'k/deck', title: 'A deck with a name that goes on and on, well past what fits on one line of a window this wide, and then some more', kind: 'pptx', name: 'Priya Venkataraghavan-Montgomery' },
    ...['Agenda', 'Roster', 'Minutes', 'Invoice', 'Survey'].map((title, i) => ({ id: `m/${i}`, title, kind: 'docx', name: 'Mo' })),
  ]
  const shared = (window.__shared = { documents, forgotten: [], kept: [], dials: [], cancelled: 0, error: null, stuck: null, unreadable: null, keep: 'now' })
  const real = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    switch (cmd) {
      case 'shared_with_me':
        if (shared.error) throw shared.error
        return [...shared.documents]
      case 'shared_with_me_forget':
        if (shared.stuck) throw shared.stuck
        shared.forgotten.push(args.id)
        shared.documents = shared.documents.filter((d) => d.id !== args.id)
        return null
      case 'shared_with_me_open':
        if (shared.unreadable) throw shared.unreadable
        return { invite: `writan-p2p://${args.id}`, seat: `seat of ${args.id}` }
      case 'shared_with_me_keep':
        shared.kept.push(args)
        if (shared.keep === 'never') return new Promise(() => {})
        if (shared.keep === 'fails') throw 'Couldn’t save the documents shared with you: the disk is full'
        return args.invite.replace('writan-p2p://', '')
      case 'collab_cancel_joins':
        shared.cancelled++
        return null
      case 'collab_send':
      case 'collab_close':
        return null
      case 'collab_connect_p2p':
        shared.dials.push({ ...args, events: null })
        return new Promise((resolve, reject) => {
          shared.host = {
            refuse: (code, message = 'The host’s own words') => reject({ code, message }),
            letIn: () => resolve({ conn: 9, token: 't', seat: args.seat }),
            say: (msg) => args.events.onmessage(Array.from(new TextEncoder().encode(JSON.stringify(msg)))),
          }
        })
    }
    return real(cmd, args, opts)
  }
}

const { browser, page, logs } = await launch({ viewport: { width: 1100, height: 800 } })
await page.addInitScript(init)

async function shoot(name, target) {
  if (!shots) return
  for (const theme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme: theme })
    await page.waitForTimeout(300)
    const path = `${shots}/${name}-${theme}.png`
    if (!target) await page.screenshot({ path })
    else {
      const box = await target.boundingBox()
      await page.screenshot({ path, clip: { x: box.x - 24, y: box.y - 24, width: box.width + 48, height: box.height + 48 } })
    }
  }
  await page.emulateMedia({ colorScheme: 'light' })
}

const row = (title) => page.locator('.shared-row', { hasText: title })
const dialog = page.locator('.shared-opening')
const titles = () => page.locator('.shared-title').allInnerTexts()
const dialed = async (n) => {
  await page.waitForFunction((n) => window.__shared.dials.length === n, n)
  return page.evaluate(() => window.__shared.dials.at(-1))
}

try {
  await start(page)
  await page.locator('.shared-row').first().waitFor()
  const section = page.getByRole('region', { name: 'Shared with me' })
  check('Home lists the documents, each with who shares it', (await titles()).length === 5 && /Launch plan\s+Sam/.test(await section.innerText()), await section.innerText())
  check('without asking any host', (await page.evaluate(() => window.__shared.dials.length)) === 0)
  check('a long title and name fit', await page.evaluate(() => [...document.querySelectorAll('.shared-list li')].every((e) => e.scrollWidth <= e.clientWidth)))
  await shoot('shared-home')

  // ── The rest of a long list
  const all = section.getByRole('button', { name: /^Show/ })
  const expanded = () => all.getAttribute('aria-expanded')
  check('a long list shows its first five, and how many there are', (await all.innerText()) === 'Show all 8' && (await expanded()) === 'false')
  await all.focus()
  await page.keyboard.press('Enter')
  check('Show all opens the rest in place, from the keyboard', (await titles()).length === 8 && (await expanded()) === 'true' && (await all.evaluate((b) => document.activeElement === b && !!document.getElementById(b.getAttribute('aria-controls'))?.querySelector('.shared-row'))))
  await shoot('shared-home-all')
  await page.keyboard.press('Enter')
  check('and closes it again', (await titles()).length === 5 && (await expanded()) === 'false')

  // ── Each answer
  await row('Budget 2027').click()
  await giveName(page, 'Lee')
  let dial = await dialed(1)
  check('opening one dials with its seat, as someone who was let in before', dial.url === 'writan-p2p://h/budget' && dial.seat === 'seat of h/budget' && dial.resume === true && dial.agent === null && typeof dial.attempt === 'number', JSON.stringify(dial))
  check('and says so meanwhile', /Opening Budget 2027…/.test(await dialog.innerText()))
  await shoot('shared-opening', dialog)
  const answers = [
    ['paused', 'Sam doesn’t have this document open right now.', true],
    ['version', 'You and Sam have different versions of Writan, and need the same one to edit together.', true],
    ['busy', 'Too many people are joining right now. Try again in a minute.', true],
    [null, 'Couldn’t reach Sam’s computer. It may be offline, Writan may be closed there, or Sam may have stopped sharing.', true],
    ['no-seat', 'You need a new code from Sam to open this document.', false],
    ['no-session', 'Sam stopped sharing this document.', false],
    ['removed', 'Sam removed you from this document.', false],
  ]
  let n = 1
  for (const [code, sentence, again] of answers) {
    await page.evaluate((code) => window.__shared.host.refuse(code), code)
    await page.locator('#shared-opening-why').waitFor()
    const text = await dialog.innerText()
    const has = async (name) => (await dialog.getByRole('button', { name, exact: true }).count()) === 1
    const focused = await dialog.evaluate((d) => document.activeElement === d)
    check(`${code ?? 'no answer'}: one sentence${again ? ', and Try again' : ''}`, (await page.locator('#shared-opening-why').innerText()) === sentence && (await has('Remove from list')) && (await has('Try again')) === again && focused && !/own words/.test(text), text)
    if (code === null) await shoot('shared-unreachable', dialog)
    if (code === 'no-session') await shoot('shared-stopped', dialog)
    if (again) await dialog.getByRole('button', { name: 'Try again' }).click()
    else {
      await dialog.getByRole('button', { name: 'Close' }).click()
      if (code !== 'removed') await row('Budget 2027').click()
    }
    if (code !== 'removed') await dialed(++n)
  }
  check('nothing leaves the list by itself when it can’t be opened', (await titles()).length === 5)

  // ── The keyboard stays in the dialog
  const focused = () => page.evaluate(() => (document.activeElement.closest('.shared-opening') ? document.activeElement.textContent.slice(0, 20) : `outside: ${document.activeElement.className}`))
  const onRow = (title) => page.waitForFunction((title) => document.activeElement?.matches('.shared-row') && document.activeElement.textContent.includes(title), title).then(() => true, () => false)
  await row('Budget 2027').focus()
  await page.keyboard.press('Enter')
  await dialed(++n)
  const seen = []
  for (const key of ['Shift+Tab', 'Shift+Tab', 'Tab', 'Tab']) {
    await page.keyboard.press(key)
    seen.push(await focused())
  }
  check('while it opens, Tab and Shift+Tab stay on Cancel', seen.every((s) => s === 'Cancel'), seen.join(', '))
  await page.evaluate(() => window.__shared.host.refuse(null))
  await page.locator('#shared-opening-why').waitFor()
  const around = []
  for (const key of ['Shift+Tab', 'Tab', 'Tab', 'Tab', 'Shift+Tab']) {
    await page.keyboard.press(key)
    around.push(await focused())
  }
  check('and go around its buttons once it failed', around.join() === 'Try again,Remove from list,Close,Try again,Close', around.join())
  await page.keyboard.press('Enter')
  check('Close gives the focus back to the row', await onRow('Budget 2027'))
  await page.keyboard.press('Enter')
  await dialed(++n)
  await page.keyboard.press('Escape')
  check('and so does Escape', await onRow('Budget 2027'))

  // ── This computer's own trouble
  await page.evaluate(() => (window.__shared.unreadable = 'Couldn’t read the documents shared with you: permission denied'))
  await row('Budget 2027').click()
  await page.locator('#shared-opening-why').waitFor()
  check('a list that can’t be read then is given as the reason, and nobody is dialed', (await page.locator('#shared-opening-why').innerText()) === 'Couldn’t read the documents shared with you: permission denied' && (await page.evaluate(() => window.__shared.dials.length)) === n, await dialog.innerText())
  await page.evaluate(() => Object.assign(window.__shared, { unreadable: null, stuck: 'Couldn’t save the documents shared with you: the disk is full' }))
  await dialog.getByRole('button', { name: 'Remove from list' }).click()
  const stuck = 'Budget 2027 is still in the list. Couldn’t save the documents shared with you: the disk is full'
  await dialog.getByRole('alert').waitFor()
  check('a removal that isn’t written says so in the dialog, which stays', (await dialog.getByRole('alert').innerText()) === stuck && (await titles()).includes('Budget 2027'))
  await shoot('shared-stuck', dialog)
  await dialog.getByRole('button', { name: 'Close' }).click()
  await page.getByRole('button', { name: /^More for Budget/ }).click()
  await page.getByRole('menuitem', { name: 'Remove from list' }).click()
  await section.getByRole('alert').waitFor()
  check('and by the list, from the menu', (await section.getByRole('alert').innerText()) === stuck && (await titles()).length === 5)
  await page.evaluate(() => (window.__shared.stuck = null))

  // ── Removing, and giving up
  await row('A deck').hover()
  await page.getByRole('button', { name: /^More for A deck/ }).click()
  await page.getByRole('menuitem', { name: 'Remove from list' }).click()
  await page.waitForFunction(() => window.__shared.forgotten.length === 1 && !document.querySelector('.shared-list')?.textContent.includes('A deck'))
  await page.waitForFunction(() => document.activeElement?.matches('.shared-row'))
  check('Remove from list takes it off, and what it said before', (await page.evaluate(() => window.__shared.forgotten.join())) === 'k/deck' && (await section.getByRole('alert').count()) === 0)
  await row('Launch plan').click()
  await dialed(++n)
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await page.waitForFunction(() => window.__shared.cancelled === 2)
  await page.evaluate(() => window.__shared.host.letIn())
  await page.waitForTimeout(200)
  check('Cancel gives up, and an answer that comes later opens nothing', (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)) === 0 && (await dialog.count()) === 0)

  // ── Coming back
  const welcome = (snapshot) => {
    window.__shared.host.letIn()
    setTimeout(() => window.__shared.host.say({ t: 'welcome', seq: 0, color: '#8a4fc4', session: { name: 'Launch plan v2.docx', kind: 'docx' }, snapshot, ops: [], features: [], peers: [{ client: 'h', name: 'Samantha', color: '#b07a4a', host: true }] }), 50)
  }
  const tabs = () => page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)
  /** Opens Launch plan again from Home while it's open. True when that goes to its tab, without dialing. */
  const again = async () => {
    await page.getByRole('tab', { name: 'Home' }).click()
    await row('Launch plan').click()
    await page.waitForTimeout(400)
    const out = { dials: await page.evaluate(() => window.__shared.dials.length), tabs: await tabs(), dialogs: await dialog.count(), home: await row('Launch plan').isVisible() }
    return { ok: out.dials === n && out.tabs === 1 && out.dialogs === 0 && !out.home, ...out }
  }
  // While it's being kept, which here never ends.
  await page.evaluate(() => (window.__shared.keep = 'never'))
  await row('Launch plan').click()
  await dialed(++n)
  await page.evaluate(welcome, docx)
  await page.waitForFunction(() => window.__docxEditor && document.querySelector('.docx-pages')?.textContent?.trim())
  await page.waitForFunction(() => window.__shared.kept.length === 1)
  const kept = await page.evaluate(() => window.__shared.kept[0])
  check('the document opens, and is kept with its name and its host’s as they are now', kept.title === 'Launch plan v2' && kept.kind === 'docx' && kept.name === 'Samantha' && kept.seat === 'seat of h/plan' && (await dialog.count()) === 0, JSON.stringify(kept))
  let twice = await again()
  check('opening it again while it’s being kept goes to the tab it’s in', twice.ok, JSON.stringify(twice))
  if (!twice.ok) await page.reload().then(() => start(page))
  else {
    await page.getByRole('button', { name: /^Close/ }).first().click()
    await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 0)
    // And when it couldn't be kept.
    await page.evaluate(() => (window.__shared.keep = 'fails'))
    await row('Launch plan').click()
    await dialed(++n)
    await page.evaluate(welcome, docx)
    await page.waitForFunction(() => window.__shared.kept.length === 2)
    twice = await again()
    check('and when it couldn’t be kept', twice.ok, JSON.stringify(twice))
  }

  // ── The end
  await page.evaluate(() => window.__shared.host.say({ t: 'end' }))
  await page.waitForFunction(() => window.__shared.forgotten.includes('h/plan'))
  check('when sharing ends it leaves the list, and the copy stays', (await tabs()) === 1)
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.waitForFunction(() => !document.querySelector('.shared-list')?.textContent.includes('Launch plan'))
  await page.evaluate(() => (window.__shared.error = 'Couldn’t read the documents shared with you: a newer Writan wrote the list.'))
  await page.getByRole('button', { name: /^More for Budget/ }).click()
  await page.getByRole('menuitem', { name: 'Remove from list' }).click()
  await section.getByText('Couldn’t read the documents shared with you').waitFor()
  check('a list that can’t be read says so', true)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
