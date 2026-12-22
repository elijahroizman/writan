// One name for the person: asked for once, where it's first needed, then used for comments, tracked
// changes and sharing, and kept in Settings. A name given to an earlier version is kept.
// node tests/stress/ui/person-name.mjs
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, giveName, shot } from './harness.mjs'

const file = resolve(import.meta.dirname, '../samples/tracked-contract.docx')
const shots = process.env.SHOTS
const logs = []

async function run(init) {
  const app = await launch({ init })
  logs.push(app.logs)
  await start(app.page)
  await open(app.page, file)
  await app.page.locator('.docx-page').first().waitFor()
  await app.page.getByRole('switch', { name: 'Track changes' }).waitFor()
  return app
}
const ask = (page) => page.getByRole('dialog', { name: 'What’s your name?' })
const select = (page, block, from, to) =>
  page.evaluate(([block, from, to]) => {
    window.__docxEditor.run({ cmd: 'select', anchor: [[block], from], focus: [[block], to] })
    window.__docxEditor.focus()
  }, [block, from, to])
const type = async (page, text) => {
  await select(page, 1, 3, 3)
  await page.keyboard.type(text)
}
async function comment(page, text) {
  await select(page, 1, 3, 11)
  await page.getByRole('button', { name: /Add comment/ }).click()
  await page.getByPlaceholder('Add a comment').fill(text)
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
}
/** The author of the saved comment, and of the saved insertion of `text`. */
async function saved(page, text) {
  const bytes = await page.evaluate(async () => {
    const s = window.__workspace.useWorkspace.getState()
    return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
  })
  const zip = await JSZip.loadAsync(Uint8Array.from(bytes))
  const xml = await zip.file('word/document.xml').async('string')
  const insertion = [...xml.matchAll(/<w:ins [^>]*w:author="([^"]*)"[^>]*>(.*?)<\/w:ins>/gs)].find((m) => m[2].includes(text))
  return { comment: (await zip.file('word/comments.xml')?.async('string'))?.match(/w:author="([^"]*)"/)?.[1], change: insertion?.[1] }
}

// ── Nobody has given a name: a comment asks, and tracked changes use the answer.
{
  const { browser, page } = await run()
  check('opening a document asks nothing', (await ask(page).count()) === 0)
  await comment(page, 'Which supplier?')
  await ask(page).waitFor()
  check('posting the first comment asks for a name, ready to type', await ask(page).getByLabel('Your name').evaluate((el) => el === document.activeElement))
  if (shots) await shot(page, `${shots}/name-dialog.png`, ask(page))
  await page.keyboard.press('Shift+Tab')
  check('Shift+Tab stays in the question', await ask(page).evaluate((el) => el.contains(document.activeElement)))
  await page.keyboard.press('Escape')
  check('Escape closes the question and keeps the comment being written', (await ask(page).count()) === 0 && (await page.getByPlaceholder('Add a comment').inputValue()) === 'Which supplier?')
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
  await giveName(page, '  Ada Byron ')
  await page.locator('.comment-text', { hasText: 'Which supplier?' }).waitFor()

  await page.getByRole('switch', { name: 'Track changes' }).click()
  check('tracking changes doesn’t ask again', (await ask(page).count()) === 0)
  await type(page, 'Zed')
  const first = await saved(page, 'Zed')
  check('the saved comment and tracked change carry the name', first.comment === 'Ada Byron' && first.change === 'Ada Byron', JSON.stringify(first))

  // Changed in Settings, it signs what comes next in the document already open.
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+,' : 'Control+,')
  const field = page.getByRole('textbox', { name: 'Your name' })
  await field.waitFor()
  check('Settings shows the name', (await field.inputValue()) === 'Ada Byron')
  if (shots) await shot(page, `${shots}/name-settings.png`, page.locator('.settings-section', { has: field }))
  await field.fill('Ada L.')
  await page.keyboard.press('Escape')
  await field.waitFor({ state: 'detached' })
  await type(page, 'Quill')
  check('a new name signs the next tracked change', (await saved(page, 'Quill')).change === 'Ada L.', JSON.stringify(await saved(page, 'Quill')))
  await page.reload()
  await page.waitForFunction(() => window.__workspace)
  check('the name is kept for next time', (await page.evaluate(() => localStorage.getItem('workspace.name'))) === 'Ada L.')
  await browser.close()
}

// ── Tracking changes doesn't ask; the first tracked change does. Cancelling isn't asked twice.
{
  const { browser, page } = await run()
  await type(page, 'Un')
  await page.getByRole('switch', { name: 'Track changes' }).click()
  await page.waitForFunction(() => window.__docxEditor.state.tracking)
  await select(page, 2, 0, 4)
  check('turning on tracking asks nothing until something is changed', (await ask(page).count()) === 0)
  await type(page, 'Q')
  await ask(page).waitFor()
  await page.getByRole('button', { name: 'Cancel' }).click()
  await type(page, 'Q')
  check('Cancel is taken as an answer', (await ask(page).count()) === 0 && (await saved(page, 'QQ')).change === 'Author')
  if (shots) await shot(page, `${shots}/name-hint.png`, page.locator('.section', { has: page.getByRole('switch', { name: 'Track changes' }) }))
  await page.getByRole('button', { name: 'Add your name' }).click()
  await giveName(page, 'Cy')
  await type(page, 'Zed')
  check('the tracked change is signed', (await saved(page, 'Zed')).change === 'Cy')
  await comment(page, 'Fine by me')
  await page.locator('.comment-text', { hasText: 'Fine by me' }).waitFor()
  check('the comment takes the same name, unasked', (await saved(page, 'Zed')).comment === 'Cy')
  await browser.close()
}

// ── A document that already tracks changes opens without asking. The change that asks is signed with the answer.
{
  const { browser, page } = await run()
  await page.evaluate(async () => {
    window.__docxEditor.setTracking(true, '')
    const s = window.__workspace.useWorkspace.getState()
    window.__fake.files.set('/tracks.docx', Uint8Array.from(await window.__workspace.getEditor(s.activeId).getBytes()))
  })
  await open(page, '/tracks.docx')
  await page.waitForFunction(() => window.__workspace.useWorkspace.getState().tabs.length === 2 && window.__docxEditor && !window.__docxEditor.progressive && window.__docxEditor.state.tracking)
  await page.waitForTimeout(500)
  check('opening a document that tracks changes asks nothing', (await ask(page).count()) === 0)
  await select(page, 1, 3, 11)
  await page.keyboard.press('Backspace')
  await ask(page).waitFor()
  await giveName(page, 'Ida')
  const mine = () => page.evaluate(() => window.__docxEditor.revisions().filter((r) => r.author === 'Ida' || r.author === 'Author').map((r) => [r.kind, r.author, r.text]))
  check('the change that asked is signed with the answer', (await mine()).map((r) => r.slice(0, 2).join()).join(';') === 'deletion,Ida', JSON.stringify(await mine()))
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+z' : 'Control+z')
  check('one undo takes it back', (await mine()).length === 0, JSON.stringify(await mine()))
  await browser.close()
}

// ── Answered while Settings is open under it: closing Settings keeps the answer.
{
  const { browser, page } = await run()
  await page.keyboard.press(process.platform === 'darwin' ? 'Meta+,' : 'Control+,')
  const field = page.locator('.settings-row').getByRole('textbox', { name: 'Your name' })
  await field.waitFor()
  await page.evaluate(() => {
    window.__docxEditor.setTracking(true, '')
    window.__docxEditor.run({ cmd: 'insertText', text: 'Zed' })
  })
  await ask(page).waitFor()
  await giveName(page, 'Bea')
  await page.keyboard.press('Escape')
  await field.waitFor({ state: 'detached' })
  check('closing Settings keeps a name given meanwhile', (await page.evaluate(() => localStorage.getItem('workspace.name'))) === 'Bea')
  await browser.close()
}

// ── Updating from a version that kept a name for comments, or only one for sharing.
for (const [key, name] of [['workspace.authorName', 'Dee'], ['workspace.collabName', 'Eli']]) {
  const { browser, page } = await run(`localStorage.setItem('${key}', '${name}')`)
  await comment(page, 'Kept')
  await page.locator('.comment-text', { hasText: 'Kept' }).waitFor()
  await page.getByRole('switch', { name: 'Track changes' }).click()
  await type(page, 'Zed')
  const s = await saved(page, 'Zed')
  check(`a name kept in ${key} is used without asking`, (await ask(page).count()) === 0 && s.comment === name && s.change === name, JSON.stringify(s))
  await browser.close()
}

{
  const { browser } = await launch()
  await done(browser, logs.flat())
}
