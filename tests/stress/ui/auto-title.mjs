// A new document is named after its text by the model from Settings (src/lib/autoTitle.ts): not before
// there's enough of it, once more when there's a page, and never one that has a file or that somebody
// named. The model is played by this script.
import { launch, start, check, done, settled, tabs } from './harness.mjs'

const { browser, page, logs } = await launch({
  init: () => {
    localStorage.setItem('workspace.model', JSON.stringify({ provider: 'claude', model: { id: 'haiku', name: 'Haiku 5.5', family: 'haiku' }, effort: 'low' }))
    localStorage.setItem('workspace.modelChecked', String(Date.now()))
    window.__asked = []
    window.__answer = 'Team Offsite: Budget.'
    window.__askNative = {
      listen: async () => {},
      invoke: async (cmd, args) => {
        if (cmd === 'agents_installed') return { mcp: false, present: true }
        if (cmd !== 'agents_ask') throw new Error(`unexpected ${cmd}`)
        window.__asked.push(args)
        if (window.__answerDelay) await new Promise((r) => setTimeout(r, window.__answerDelay))
        return window.__answer
      },
    }
  },
})
const asked = () => page.evaluate(() => window.__asked)
const titles = async () => (await tabs(page)).map((t) => t.title).join()
const make = async (kind) => {
  await page.evaluate((k) => window.__workspace.useWorkspace.getState().newDocument(k), kind)
}
const text = (n, word = 'offsite') => Array.from({ length: n }, (_, i) => `${word}${i}`).join(' ')
const paste = async (words) => {
  await page.locator('.view[data-active="true"] .cm-content').click()
  await page.keyboard.press('Control+End')
  await page.keyboard.insertText(words)
}
/** Long enough for a pause and the answer. */
const pause = () => page.waitForTimeout(3600)
const isNamed = (title) => settled(titles, (t) => t.includes(title), 8000).then((t) => t.includes(title))

try {
  await start(page)
  await make('txt')
  await paste(text(30))
  await pause()
  check('a document with little in it isn’t asked about', (await asked()).length === 0 && (await titles()) === 'Untitled Text', await titles())
  await paste(` ${text(40, 'plan')}`)
  check('with enough it gets a name that a file can have', await isNamed('Team Offsite - Budget'), await titles())
  const [first] = await asked()
  check('from the chosen model, asked about the text alone', first.agent === 'claude' && first.pick.model === 'haiku' && first.prompt.startsWith('<document>\noffsite0') && !('cwd' in first), JSON.stringify(first).slice(0, 200))
  await paste(` ${text(60, 'more')}`)
  await pause()
  check('it isn’t asked again for a little more', (await asked()).length === 1)
  await page.evaluate(() => (window.__answer = 'Offsite Budget and Schedule'))
  await paste(` ${text(200, 'page')}`)
  check('but once there’s a page', await isNamed('Offsite Budget and Schedule'), await titles())
  await paste(` ${text(400, 'rest')}`)
  await pause()
  check('and that name is the last', (await asked()).length === 2)

  // The person's own name wins, also when it comes while the model thinks.
  await make('txt')
  await page.evaluate(() => ((window.__answerDelay = 1500), (window.__answer = 'Too Late')))
  await paste(text(80))
  await page.waitForFunction(() => window.__asked.length === 3, null, { timeout: 8000 })
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    return ws.rename({ tabId: ws.activeId }, 'Mine')
  })
  await page.waitForTimeout(2000)
  await paste(` ${text(300)}`)
  await pause()
  check('a document someone named keeps that name', (await titles()).endsWith(',Mine') && (await asked()).length === 3, await titles())

  // An answer that isn't a name, and Word
  await page.evaluate(() => ((window.__answerDelay = 0), (window.__answer = 'NONE')))
  await make('docx')
  await page.waitForFunction(() => window.__docxEditor)
  await page.evaluate((words) => window.__docxEditor.run({ cmd: 'insertText', text: words }), text(70, 'word'))
  await page.waitForFunction(() => window.__asked.length === 4, null, { timeout: 8000 })
  await page.waitForTimeout(300)
  check('a Word document is asked about too, and stays untitled without a name', (await titles()).endsWith('Untitled Document') && (await asked())[3].prompt.includes('word69'), await titles())

  await page.evaluate(() => window.__ask.choose(null))
  await make('txt')
  await paste(text(90))
  await pause()
  check('nothing is asked without a chosen model', (await asked()).length === 4)
} catch (err) {
  check('ran to the end', false, String(err?.stack ?? err))
} finally {
  await done(browser, logs)
}
