// Comments in a shared Word document: one person comments, and the other sees it, answers and
// resolves it, on a file that has a comment of its own. Then both at once, undo, and what the
// host saves, which LibreOffice reads too when it's installed.
//
// Shares through a relay of its own (startRelay in harness.mjs), which has to be built first:
//   cd src-tauri && cargo build -p collab-relay
// SHOTS=dir saves screenshots.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import JSZip from 'jszip'
import { launch, start, check, done, giveName, shot, startRelay, TMP } from './harness.mjs'

const shots = process.env.SHOTS
const [a, b, relay] = await Promise.all([launch({ tauri: false }), launch({ tauri: false }), startRelay()])
await Promise.all([relay.share(a.page), relay.share(b.page)])
const logs = []
a.page.on('pageerror', (e) => logs.push(`[pageerror a] ${e.message}`))
b.page.on('pageerror', (e) => logs.push(`[pageerror b] ${e.message}`))

// The guest's changes, held back on their way to the relay while `hold` is on.
let hold = false
let held = []
let toRelay = null
await b.page.routeWebSocket((url) => url.href.startsWith(relay.url), (ws) => {
  toRelay = ws.connectToServer()
  ws.onMessage((m) => {
    if (hold && typeof m === 'string' && m.startsWith('{"t":"op"')) held.push(m)
    else toRelay.send(m)
  })
  toRelay.onMessage((m) => ws.send(m))
})
const release = () => {
  hold = false
  for (const m of held) toRelay.send(m)
  held = []
}

const W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main'
const REL = 'http://schemas.openxmlformats.org/package/2006/relationships'
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const CT = 'application/vnd.openxmlformats-officedocument.wordprocessingml'
const para = (text) => `<w:p><w:r><w:t xml:space="preserve">${text}</w:t></w:r></w:p>`
const mark = (name) => `<w:${name} w:id="0"/>`

async function source() {
  const zip = new JSZip()
  zip.file(
    '[Content_Types].xml',
    `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="${CT}.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="${CT}.comments+xml"/></Types>`,
  )
  zip.file('_rels/.rels', `<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}/officeDocument" Target="word/document.xml"/></Relationships>`)
  zip.file('word/_rels/document.xml.rels', `<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}/comments" Target="comments.xml"/></Relationships>`)
  zip.file(
    'word/document.xml',
    `<w:document xmlns:w="${W}"><w:body>${para('The budget covers three years.')}<w:p><w:r><w:t xml:space="preserve">Costs are </w:t></w:r>${mark('commentRangeStart')}<w:r><w:t>estimates</w:t></w:r>${mark('commentRangeEnd')}<w:r>${mark('commentReference')}</w:r><w:r><w:t>.</w:t></w:r></w:p>${para('A final version follows in March.')}<w:sectPr/></w:body></w:document>`,
  )
  zip.file('word/comments.xml', `<w:comments xmlns:w="${W}"><w:comment w:id="0" w:author="Wes" w:date="2026-01-05T09:00:00Z" w:initials="W">${para('Whose estimates?')}</w:comment></w:comments>`)
  return [...(await zip.generateAsync({ type: 'uint8array' }))]
}

const threads = (page) =>
  page.evaluate(() =>
    [...document.querySelectorAll('.view[data-active="true"] .comment')].map((c) => ({
      author: c.querySelector('.comment-author').textContent,
      on: c.querySelector('.comment-quote')?.textContent ?? '',
      lost: !!c.querySelector('.comment-quote.lost'),
      resolved: c.classList.contains('resolved'),
      said: [...c.querySelectorAll('.comment-text')].map((t) => t.textContent),
      by: [...c.querySelectorAll('.comment-author')].map((t) => t.textContent),
    })),
  )
const marks = (page) => page.evaluate(() => (window.__docxEditor.overlay.marks ?? []).filter((m) => m[5] === 'comments').length)
const card = (page, text) => page.locator('.view[data-active="true"] .comment').filter({ has: page.locator('.comment-text', { hasText: text }) })
/** Waits until a page's comments satisfy `ok`, and returns them. */
async function until(page, ok) {
  let now = await threads(page)
  for (let i = 0; i < 100 && !ok(now); i++) {
    await page.waitForTimeout(50)
    now = await threads(page)
  }
  return now
}
const same = async () => {
  const mine = JSON.stringify(await threads(a.page))
  return JSON.stringify(await until(b.page, (t) => JSON.stringify(t) === mine)) === mine
}
/** Selects `text` in body paragraph `block`. */
const select = (page, block, text) =>
  page.evaluate(
    ([block, text]) => {
      const e = window.__docxEditor
      const at = JSON.parse(e.doc.paragraphs())[block].text.indexOf(text)
      e.run({ cmd: 'select', anchor: [[block], at], focus: [[block], at + text.length] })
    },
    [block, text],
  )
async function comment(page, block, on, text) {
  await select(page, block, on)
  await page.getByRole('button', { name: /Add comment/ }).click()
  await page.getByPlaceholder('Add a comment').fill(text)
  await page.getByRole('button', { name: 'Comment', exact: true }).click()
}
async function reply(page, to, text) {
  await card(page, to).locator('.comment-text').first().click()
  await card(page, to).getByPlaceholder('Reply').fill(text)
  await card(page, to).getByRole('button', { name: 'Reply', exact: true }).click()
}
const edit = (page, cmd) => page.evaluate((cmd) => void window.__docxEditor.run(cmd), cmd)

try {
  await Promise.all([start(a.page), start(b.page)])
  const bytes = await source()
  await a.page.evaluate((bytes) => window.__workspace.useWorkspace.getState().openUnsaved(new Uint8Array(bytes), 'Budget.docx'), bytes)
  await a.page.waitForFunction(() => window.__docxEditor)
  await a.page.getByRole('button', { name: 'Share on your network' }).click()
  await a.page.getByRole('dialog', { name: 'Share on your network' }).getByRole('button', { name: /^(Save and )?Share$/ }).click()
  await giveName(a.page, 'Ada')
  const invite = a.page.getByRole('textbox', { name: 'Invite link' })
  await invite.waitFor()
  await a.page.waitForFunction(() => document.querySelector('.share-panel h2')?.textContent === 'Shared on your network')
  const link = await invite.inputValue()
  await a.page.keyboard.press('Escape')

  await b.page.getByRole('button', { name: 'Join a shared document…' }).click()
  const dialog = b.page.getByRole('dialog', { name: 'Join a shared document' })
  await dialog.getByLabel('Code or link').fill(link)
  await dialog.getByRole('button', { name: 'Join' }).click()
  await giveName(b.page, 'Bo')
  await dialog.waitFor({ state: 'detached' })
  await b.page.waitForFunction(() => document.querySelector('.docx-pages')?.textContent?.includes('final version'))
  let there = await until(b.page, (t) => t.length === 1)
  check('the guest has the file’s own comment', there[0]?.said[0] === 'Whose estimates?' && there[0].author === 'Wes' && there[0].on === 'estimates', JSON.stringify(there))
  for (const page of [a.page, b.page]) check('nothing says comments aren’t shared', !(await page.locator('body').innerText()).includes('aren’t shared'))

  // One comments; the other sees it, answers and resolves it.
  await comment(a.page, 0, 'three years', 'Is that enough?')
  there = await until(b.page, (t) => t.length === 2)
  check('the guest sees the host’s comment, on its text and with their name', there[0]?.said[0] === 'Is that enough?' && there[0].on === 'three years' && there[0].author === 'Ada', JSON.stringify(there))
  check('its text is marked on the guest’s page', (await marks(b.page)) === 2, String(await marks(b.page)))
  await reply(b.page, 'Is that enough?', 'Two would do.')
  there = await until(a.page, (t) => t[0]?.said.length === 2)
  check('the host sees the answer, with the guest’s name', there[0]?.said[1] === 'Two would do.' && there[0].by[1] === 'Bo', JSON.stringify(there))
  if (shots) {
    await shot(a.page, `${shots}/comments-host-light.png`)
    await shot(b.page, `${shots}/comments-guest-light.png`)
  }
  await card(b.page, 'Whose estimates?').getByRole('button', { name: 'Resolve' }).click()
  there = await until(a.page, (t) => t[1]?.resolved)
  check('the host sees the file’s comment resolved', !!there[1]?.resolved, JSON.stringify(there))
  check('and its mark is gone', (await marks(a.page)) === 1, String(await marks(a.page)))

  // The text it's on changes under it, then goes, and comes back.
  await select(b.page, 0, 'three')
  await edit(b.page, { cmd: 'insertText', text: 'four' })
  there = await until(a.page, (t) => t[0]?.on === 'four years')
  check('the comment stays on its text as the guest changes it', there[0]?.on === 'four years', JSON.stringify(there))
  await edit(b.page, { cmd: 'undo' })
  await until(a.page, (t) => t[0]?.on === 'three years')
  await edit(b.page, { cmd: 'deleteBlocks', container: [], from: 0, to: 0 })
  there = await until(a.page, (t) => t[0]?.lost)
  check('a comment whose text is deleted stays, and shows what it was on', there[0]?.lost && there[0].on === 'three years', JSON.stringify(there))
  if (shots) await shot(a.page, `${shots}/comments-lost-light.png`)
  await edit(b.page, { cmd: 'undo' })
  there = await until(a.page, (t) => !t[0]?.lost)
  check('undoing that puts it back on its text', there[0]?.on === 'three years' && !there[0].lost, JSON.stringify(there))

  // Both at once: the host deletes what the guest is answering.
  hold = true
  await reply(b.page, 'Is that enough?', 'Or one.')
  await card(a.page, 'Is that enough?').getByRole('button', { name: 'Delete thread' }).click()
  await until(a.page, (t) => t.length === 1)
  release()
  there = await until(a.page, (t) => t.length === 2)
  check('an answer made while the comment was deleted brings it back', there[0]?.said.join('|') === 'Is that enough?|Two would do.|Or one.', JSON.stringify(there))
  check('for both', await same())

  // Undo takes back this copy's own, for both.
  await comment(b.page, 2, 'March', 'April?')
  await until(a.page, (t) => t.length === 3)
  check('and the guest can comment', await same())
  await edit(b.page, { cmd: 'undo' })
  there = await until(a.page, (t) => t.length === 2)
  check('undoing a comment takes it from everyone', there.length === 2 && (await same()), JSON.stringify(there))
  await edit(b.page, { cmd: 'redo' })
  await until(a.page, (t) => t.length === 3)
  check('and doing it again gives it back', await same())
  for (const [who, page] of [['host', a.page], ['guest', b.page]]) {
    if (!shots) break
    await page.emulateMedia({ colorScheme: 'dark' })
    await shot(page, `${shots}/comments-${who}-dark.png`)
  }

  // What the host saves.
  const saved = Uint8Array.from(await a.page.evaluate(async () => [...(await window.__workspace.getEditor(window.__workspace.useWorkspace.getState().activeId).getBytes())]))
  const zip = await JSZip.loadAsync(saved)
  const [doc, comments, ex, types] = await Promise.all(['word/document.xml', 'word/comments.xml', 'word/commentsExtended.xml', '[Content_Types].xml'].map((p) => zip.file(p)?.async('string') ?? ''))
  const written = [...comments.matchAll(/<w:comment [^>]*>.*?<\/w:comment>/gs)].map(([c]) => ({
    id: /w:id="(.*?)"/.exec(c)[1],
    author: /w:author="(.*?)"/.exec(c)[1],
    date: /w:date="(.*?)"/.exec(c)[1],
    para: /w14:paraId="(.*?)"/.exec(c)?.[1],
    text: [...c.matchAll(/<w:t[ >].*?<\/w:t>/gs)].map(([t]) => t.replace(/<[^>]*>/g, '')).join(''),
  }))
  const by = (text) => written.find((c) => c.text === text)
  check('the file has everyone’s comments, under their own names', written.map((c) => `${c.author}: ${c.text}`).sort().join('|') === 'Ada: Is that enough?|Bo: April?|Bo: Or one.|Bo: Two would do.|Wes: Whose estimates?', JSON.stringify(written))
  check('and when they were made', by('Whose estimates?').date === '2026-01-05T09:00:00Z' && written.every((c) => /^\d{4}-\d\d-\d\dT[\d:]{8}Z$/.test(c.date)))
  for (const { id, text } of written) {
    const n = ['commentRangeStart', 'commentRangeEnd', 'commentReference'].map((m) => doc.split(`<w:${m} w:id="${id}"`).length - 1)
    check(`“${text}” is marked in the text once`, n.join() === '1,1,1', n.join())
  }
  const entry = (c) => new RegExp(`<w15:commentEx [^>]*w15:paraId="${c.para}"[^>]*>`).exec(ex)?.[0] ?? ''
  check('answers point at the comment they answer', [by('Two would do.'), by('Or one.')].every((c) => entry(c).includes(`paraIdParent="${by('Is that enough?').para}"`)), ex)
  check('and the resolved one is done', entry(by('Whose estimates?')).includes('done="1"') && entry(by('April?')).includes('done="0"'), ex)
  check('the file says it has them', types.includes('/word/commentsExtended.xml'))

  // It opens again with the same comments, here and in LibreOffice.
  const before = await threads(a.page)
  const c = await launch({ tauri: false })
  await start(c.page)
  await c.page.evaluate((bytes) => window.__workspace.useWorkspace.getState().openUnsaved(new Uint8Array(bytes), 'Saved.docx'), [...saved])
  const again = await until(c.page, (t) => t.length === 3)
  check('the saved file opens with the same comments', JSON.stringify(again) === JSON.stringify(before), JSON.stringify([again, before]))
  await c.browser.close()
  const dir = mkdtempSync(join(TMP, 'comments-'))
  try {
    writeFileSync(join(dir, 'saved.docx'), saved)
    execFileSync('soffice', [`-env:UserInstallation=file://${dir}/profile`, '--headless', '--convert-to', 'fodt', '--outdir', dir, join(dir, 'saved.docx')], { stdio: 'pipe' })
    const odf = readFileSync(join(dir, 'saved.fodt'), 'utf8')
    const notes = [...odf.matchAll(/<office:annotation [\s\S]*?<\/office:annotation>/g)].map(([n]) => `${/<dc:creator>(.*?)</.exec(n)?.[1]}: ${n.slice(n.indexOf('<text:p')).replace(/<[^>]*>/g, '').trim()}`)
    check('LibreOffice reads all five', notes.sort().join('|') === written.map((c) => `${c.author}: ${c.text}`).sort().join('|'), JSON.stringify(notes))
    check('and which is resolved', (odf.match(/loext:resolved="true"/g) ?? []).length === 1)
  } catch (e) {
    if (e.code !== 'ENOENT') throw e
    console.log('SKIP  LibreOffice isn’t installed')
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }

  // The host goes on alone with everyone's comments.
  await a.page.getByRole('button', { name: 'Shared on your network' }).click()
  await a.page.getByRole('button', { name: 'Stop sharing' }).click()
  await a.page.keyboard.press('Escape')
  await reply(a.page, 'April?', 'March.')
  there = await until(a.page, (t) => t[2]?.said.length === 2)
  check('comments go on after sharing stops', there[2]?.said.join('|') === 'April?|March.', JSON.stringify(there))
} catch (e) {
  check('the test ran to its end', false, String(e?.stack ?? e))
  if (shots) await Promise.allSettled([a.page.screenshot({ path: `${shots}/comments-failed-a.png` }), b.page.screenshot({ path: `${shots}/comments-failed-b.png` })])
}
await b.browser.close()
await done(a.browser, logs)
