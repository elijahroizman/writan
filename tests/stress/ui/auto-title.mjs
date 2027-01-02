// A new document is named after its text by Writan's own model (src/lib/autoTitle.ts): not unless that's
// turned on, not before there's enough of it, once more when there's a page, and never one that has a
// file or that somebody named. No provider is chosen, and none is asked.
import { BASE, launch, start, check, done, settled, tabs } from './harness.mjs'

const { browser, page, logs } = await launch({
  init: () => {
    window.__asked = []
    window.__askNative = {
      listen: async () => {},
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: false, present: true }
        window.__asked.push({ cmd, args })
        throw new Error(`unexpected ${cmd}`)
      },
    }
  },
})
const loads = []
const outside = []
page.on('request', (request) => {
  const url = new URL(request.url())
  if (/nameModel/.test(url.pathname)) loads.push(url.href)
  if (/^https?:$/.test(url.protocol) && url.hostname !== new URL(BASE).hostname) outside.push(url.href)
})
const naming = (on) => page.evaluate((v) => window.__ai.useAi.getState().setFeature('naming', v), on)
const ai = (on) => page.evaluate((v) => window.__ai.useAi.getState().setOn(v), on)
const titles = async () => (await tabs(page)).map((t) => t.title)
const last = async () => (await titles()).at(-1)
const make = (kind) => page.evaluate((k) => window.__workspace.useWorkspace.getState().newDocument(k), kind)
const paste = async (words) => {
  await page.locator('.view[data-active="true"] .cm-content').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.insertText(words)
}
/** Long enough for a pause and the name. */
const pause = () => page.waitForTimeout(4000)
const isNamed = (title) => settled(last, (t) => t === title, 12000).then((t) => t === title)
const read = (n) => settled(async () => loads.length, (k) => k >= n, 12000)

const TITLE = 'Cargo Bikes: How Market Traders Could Share Them'
const SECOND = 'How Six Cargo Bikes Would Help the Market Traders'
const START = `${TITLE}\n\nWe ask the council for six electric cargo bikes that traders can borrow.`
const MORE = ' Most stalls are restocked by van between six and eight in the morning, which blocks the street and is the biggest single cost that traders have after the rent. A bike carries as much as a small van, needs no parking space, and costs a few pence a day to run. We would keep the bikes at the market, and the traders would book them by phone.'
const PAGE = ' The bikes would be shared by all the stalls, and each trader would sign for one in the morning.'.repeat(14)

try {
  await start(page)
  await make('txt')
  await paste(START + MORE)
  await pause()
  check('nothing is named until that’s turned on', (await last()) === 'Untitled Text' && !loads.length, await last())
  await naming(true)
  await make('txt')
  await paste(START)
  await pause()
  check('nor a document with little in it, and the model isn’t loaded', (await last()) === 'Untitled Text 2' && !loads.length, await last())
  await paste(MORE)
  check('with enough it gets a name from its text that a file can have', await isNamed(TITLE.replace(':', ' -')), await last())
  check('without a provider', (await page.evaluate(() => window.__asked.length)) === 0)
  const first = loads.length
  await paste(' And one more thing about the bikes.')
  await pause()
  check('it isn’t read again for a little more', loads.length === first)
  // Written again under another title, at a page long.
  await page.keyboard.press('Control+a')
  await page.keyboard.insertText(`${SECOND}\n\nWe ask the council for six electric cargo bikes that traders can borrow.${MORE}${PAGE}`)
  check('but once there’s a page it gets a better one', (await isNamed(SECOND)) && loads.length === first + 1, await last())
  await paste(PAGE)
  await pause()
  check('and that name is the last', loads.length === first + 1 && (await last()) === SECOND, await last())

  // The person's own name wins.
  await make('txt')
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.rename({ tabId: ws.activeId }, 'Mine')
  })
  await paste(START + MORE)
  await pause()
  check('a document someone named keeps that name', (await last()) === 'Mine' && loads.length === first + 1, await last())

  // Also when it comes while the name is being found.
  const hold = async (act) => {
    let go
    const held = new Promise((r) => (go = r))
    let reached
    const asked = new Promise((r) => (reached = r))
    await page.route(/nameModel/, async (route) => {
      reached()
      await held
      await route.continue()
    })
    await make('txt')
    await paste(START + MORE)
    await asked
    await act()
    go()
    await page.waitForTimeout(1500)
    await page.unroute(/nameModel/)
  }
  await hold(() => page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.rename({ tabId: ws.activeId }, 'Mine too')
  }))
  check('nor does a name that was being found replace it', (await last()) === 'Mine too', await last())
  await hold(() => naming(false))
  check('and one that was being found when naming went off isn’t used', (await last()).startsWith('Untitled'), await last())
  await naming(true)
  const held = loads.length

  // Word, and text in which nothing says what it is
  await make('docx')
  await page.waitForFunction(() => window.__docxEditor)
  await page.evaluate((text) => window.__docxEditor.run({ cmd: 'insertText', text }), Array.from({ length: 70 }, (_, i) => `word${i}`).join(' '))
  await read(held + 1)
  await page.waitForTimeout(1000)
  check('a Word document is read too, and stays untitled when nothing is clearly its name', (await last()) === 'Untitled Document' && loads.length === held + 1, await last())

  await make('latex')
  await page.locator('.view[data-active="true"] .cm-content').click()
  await page.keyboard.press('Control+a')
  await page.keyboard.insertText(`\\documentclass{article}\n\\title[Bikes]{A Cargo \\emph{Bike} Scheme\\\\[1em]\n  for the Caf{\\'e} Traders}\n\\begin{document}\n\\maketitle\n${START.split('\n').at(-1)}${MORE}\n\\end{document}`)
  check('LaTeX gets its title', await isNamed('A Cargo Bike Scheme for the Café Traders'), await last())
  const before = loads.length

  // Turned off while an edit waits
  await make('txt')
  await paste(START + MORE)
  await ai(false)
  await pause()
  check('nothing is named with the main switch off, not even for an edit before', (await last()).startsWith('Untitled') && loads.length === before, await last())
  await ai(true)
  await paste(' More.')
  check('and turning it on again names it', await isNamed(TITLE.replace(':', ' -')), await last())
  check('nothing was asked of a provider or sent anywhere', (await page.evaluate(() => window.__asked.length)) === 0 && !outside.length, outside.join())
} catch (err) {
  check('ran to the end', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
