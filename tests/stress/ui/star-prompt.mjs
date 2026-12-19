// The GitHub star question (src/lib/starPrompt.ts): asked once, after three different documents
// are saved. With a GitHub login it stars in place; without one it opens the repository page.
import assert from 'node:assert/strict'
import { launch, start, done, check } from './harness.mjs'

const REPO = 'https://github.com/elijahroizman/writan'

const { browser, page, logs } = await launch()

/** Stands in for src-tauri/src/github_star.rs. */
const fakeGitHub = (starred, stars) =>
  page.evaluate(
    ({ starred, stars }) => {
      const bridge = window.__TAURI_INTERNALS__
      const invoke = bridge.invoke
      window.starCalls = []
      bridge.invoke = async (cmd, ...args) => {
        if (cmd === 'github_starred' || cmd === 'github_star') {
          window.starCalls.push(cmd)
          return cmd === 'github_starred' ? starred : stars
        }
        return invoke(cmd, ...args)
      }
    },
    { starred, stars },
  )

const saveTo = (path) =>
  page.evaluate(async (path) => {
    const { useWorkspace: ws, getEditor } = window.__workspace
    ws.getState().newDocument('md')
    while (!getEditor(ws.getState().activeId)) await new Promise((r) => setTimeout(r, 50))
    return ws.getState().save(undefined, { to: path })
  }, path)

const question = page.getByRole('dialog', { name: 'Enjoying Writan?' })

try {
  await start(page)
  // The harness marks the question as asked; start counting from none.
  await page.evaluate(() => localStorage.setItem('writan.starPrompt', '{}'))
  await fakeGitHub(false, true)
  assert.equal(await saveTo('/tmp/star-a.md'), true)
  assert.equal(await saveTo('/tmp/star-a.md'), true)
  assert.equal(await saveTo('/tmp/star-b.md'), true)
  await page.waitForTimeout(4000)
  check('two different documents saved: no question', (await question.count()) === 0)

  // Reloading before the question shows leaves it for the next save.
  assert.equal(await saveTo('/tmp/star-c.md'), true)
  await page.reload()
  await page.waitForFunction(() => window.__workspace)
  await page.waitForTimeout(4000)
  check('reloading before the question shows: no question yet', (await question.count()) === 0)
  await fakeGitHub(false, true)
  assert.equal(await saveTo('/tmp/star-a.md'), true)
  await question.waitFor()
  check('the next save after three different documents asks', true)
  check('Not Now has focus, not the star button', (await page.evaluate(() => document.activeElement?.textContent)) === 'Not Now')
  await question.getByRole('button', { name: 'Star on GitHub' }).click()
  await page.getByRole('dialog', { name: 'Thanks for the star' }).waitFor()
  check('stars in place with a GitHub login', (await page.evaluate(() => window.starCalls.join())) === 'github_starred,github_star')
  check('no browser page opened', (await page.evaluate(() => window.__fake.opened)).length === 0)
  await page.getByRole('button', { name: 'OK' }).click()

  await saveTo('/tmp/star-d.md')
  await page.waitForTimeout(4000)
  check('asks only once', (await question.count()) === 0)

  // No GitHub login: the repository page opens.
  await page.evaluate(() => localStorage.setItem('writan.starPrompt', '{}'))
  await fakeGitHub(null, false)
  for (const name of ['e', 'f', 'g']) await saveTo(`/tmp/star-${name}.md`)
  await question.getByRole('button', { name: 'Star on GitHub' }).click()
  await page.waitForFunction((url) => window.__fake.opened.includes(url), REPO)
  check('opens the repository page without a GitHub login', true)

  // Already starred: never asked.
  await page.evaluate(() => localStorage.setItem('writan.starPrompt', '{}'))
  await fakeGitHub(true, false)
  for (const name of ['h', 'i', 'j']) await saveTo(`/tmp/star-${name}.md`)
  await page.waitForTimeout(4000)
  check('someone who starred it already is not asked', (await question.count()) === 0)

  // Enter after a click on the question's text answers Not Now.
  await page.evaluate(() => localStorage.setItem('writan.starPrompt', '{}'))
  await fakeGitHub(false, true)
  for (const name of ['k', 'l', 'm']) await saveTo(`/tmp/star-${name}.md`)
  await question.getByRole('heading', { name: 'Enjoying Writan?' }).click()
  await page.keyboard.press('Enter')
  await question.waitFor({ state: 'detached' })
  check('Enter answers Not Now', (await page.evaluate(() => window.starCalls.join())) === 'github_starred')
} catch (err) {
  check('star prompt', false, err.message)
} finally {
  await done(browser, logs)
}
