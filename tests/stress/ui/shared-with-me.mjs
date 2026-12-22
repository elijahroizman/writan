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
    { id: 'h/plan', title: 'Launch plan', kind: 'docx', name: 'Sam', opened: 1766400000 },
    { id: 'h/budget', title: 'Budget 2027', kind: 'xlsx', name: 'Sam', opened: 1766300000 },
    { id: 'k/deck', title: 'A deck with a name that goes on and on, well past what fits on one line of a window this wide, and then some more', kind: 'pptx', name: 'Priya Venkataraghavan-Montgomery', opened: 1766200000 },
  ]
  const shared = (window.__shared = { documents, forgotten: [], kept: [], dials: [], cancelled: 0, error: null })
  const real = window.__TAURI_INTERNALS__.invoke
  window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
    switch (cmd) {
      case 'shared_with_me':
        if (shared.error) throw shared.error
        return [...shared.documents]
      case 'shared_with_me_forget':
        shared.forgotten.push(args.id)
        shared.documents = shared.documents.filter((d) => d.id !== args.id)
        return null
      case 'shared_with_me_open':
        return { invite: `writan-p2p://${args.id}`, seat: `seat of ${args.id}` }
      case 'shared_with_me_keep':
        shared.kept.push(args)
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
  check('Home lists the documents, each with who shares it', (await titles()).length === 3 && /Launch plan\s+Sam/.test(await section.innerText()), await section.innerText())
  check('without asking any host', (await page.evaluate(() => window.__shared.dials.length)) === 0)
  check('a long title and name fit', await page.evaluate(() => [...document.querySelectorAll('.shared-list li')].every((e) => e.scrollWidth <= e.clientWidth)))
  await shoot('shared-home')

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
  check('nothing leaves the list by itself when it can’t be opened', (await titles()).length === 3)

  // ── Removing, and giving up
  await row('A deck').hover()
  await page.getByRole('button', { name: /^More for A deck/ }).click()
  await page.getByRole('menuitem', { name: 'Remove from list' }).click()
  await page.waitForFunction(() => document.querySelectorAll('.shared-row').length === 2)
  check('Remove from list takes it off', (await page.evaluate(() => window.__shared.forgotten.join())) === 'k/deck')
  await row('Launch plan').click()
  await dialed(++n)
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await page.waitForFunction(() => window.__shared.cancelled === 1)
  await page.evaluate(() => window.__shared.host.letIn())
  await page.waitForTimeout(200)
  check('Cancel gives up, and an answer that comes later opens nothing', (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)) === 0 && (await dialog.count()) === 0)

  // ── Coming back
  await row('Launch plan').click()
  await dialed(++n)
  await page.evaluate((snapshot) => {
    window.__shared.host.letIn()
    setTimeout(() => window.__shared.host.say({ t: 'welcome', seq: 0, color: '#8a4fc4', session: { name: 'Launch plan v2.docx', kind: 'docx' }, snapshot, ops: [], features: [], peers: [{ client: 'h', name: 'Samantha', color: '#b07a4a', host: true }] }), 50)
  }, docx)
  await page.waitForFunction(() => window.__docxEditor && document.querySelector('.docx-pages')?.textContent?.trim())
  await page.waitForFunction(() => window.__shared.kept.length === 1)
  const kept = await page.evaluate(() => window.__shared.kept[0])
  check('the document opens, and is kept with its name and its host’s as they are now', kept.title === 'Launch plan v2' && kept.kind === 'docx' && kept.name === 'Samantha' && kept.seat === 'seat of h/plan' && (await dialog.count()) === 0, JSON.stringify(kept))
  await page.getByRole('tab', { name: 'Home' }).click()
  await row('Launch plan').click()
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().activeId !== null && !document.querySelector('.shared-opening'))
  check('opening it again goes to the tab it’s in', (await page.evaluate(() => window.__shared.dials.length)) === n && (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)) === 1)

  // ── The end
  await page.evaluate(() => window.__shared.host.say({ t: 'end' }))
  await page.waitForFunction(() => window.__shared.forgotten.includes('h/plan'))
  check('when sharing ends it leaves the list, and the copy stays', (await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)) === 1)
  await page.getByRole('tab', { name: 'Home' }).click()
  await page.waitForFunction(() => document.querySelectorAll('.shared-row').length === 1)
  await page.evaluate(() => (window.__shared.error = 'Couldn’t read the documents shared with you: a newer Writan wrote the list.'))
  await page.getByRole('button', { name: /^More for Budget/ }).click()
  await page.getByRole('menuitem', { name: 'Remove from list' }).click()
  await section.getByText('Couldn’t read the documents shared with you').waitFor()
  check('a list that can’t be read says so', true)
} catch (err) {
  check('the run finished', false, String(err?.stack ?? err))
}
await done(browser, logs)
