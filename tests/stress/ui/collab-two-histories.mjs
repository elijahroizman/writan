// The host goes on without changes a guest already has, because older files of theirs were put back. The guest's Writan
// goes back to what both have and brings the rest: everyone ends up with everything, once, in one document. Also when it
// stops in the middle.
//
// Both pages do what the app's do (`appPair` in harness.mjs). Build their relay first:
//   cd src-tauri && cargo build -p collab-relay
import { copyFileSync } from 'node:fs'
import { appPair, check, settled, tabs } from './harness.mjs'

const p = await appPair('collab-two-histories')
const { a, b } = p
/** One change a letter. */
const letters = (page, words) => page.evaluate((words) => [...words].forEach((c) => window.__docxEditor.run({ cmd: 'insertText', text: c })), words)
const flat = async (page) => (await p.text(page)).replace(/\s+/g, ' ')
/** Both have each of `words` once, and the same document. */
const all = async (...words) => {
  const whole = (t) => words.every((w) => t.split(w).length === 2)
  const [ta, tb] = [await settled(() => flat(a.page), whole), await settled(() => flat(b.page), whole)]
  return [whole(ta) && ta === tb, JSON.stringify(words.map((w) => [w, ta.split(w).length - 1, tb.split(w).length - 1]))]
}
const oneTab = async () => (await tabs(b.page)).map((t) => t.title).join() === 'Plan'

try {
  const file = await p.begin('docx')
  /** The host's files, as a backup has them. */
  const backUp = () => [file, p.hostLog()].forEach((f) => copyFileSync(f, `${f}.earlier`))
  const putBack = () => [file, p.hostLog()].forEach((f) => copyFileSync(`${f}.earlier`, f))
  await p.type(b.page, 'Early.')
  await p.has(a.page, 'Early.')
  backUp()
  await p.type(b.page, 'Guest later.')
  await p.has(a.page, 'Guest later.')
  await p.type(a.page, 'Host later.')
  await p.has(b.page, 'Host later.')
  await p.hostCrashes(async () => {
    await p.type(b.page, 'Guest alone.')
    putBack()
  })
  check('the guest has everything still', (await p.has(b.page, 'Host later.')) && (await p.has(b.page, 'Guest alone.')))
  check('in one tab that’s live, and nothing to say about it', (await p.live(b.page)) && (await oneTab()) && !(await p.banner(b.page)), await p.banner(b.page))
  check('both have it all, once', ...(await all('Early.', 'Guest later.', 'Host later.', 'Guest alone.')))
  await p.type(a.page, 'Host again.')
  await p.type(b.page, 'Guest again.')
  check('and they go on together', ...(await all('Host again.', 'Guest again.')))
  check('nothing is left to send', (await settled(p.unsent, (u) => !u)) === false)

  // ── The guest's Writan stops in the middle of bringing
  const [far, near] = ['The guest wrote a sentence here. ', 'And the host wrote another one there. ']
  backUp()
  await letters(b.page, far)
  await p.has(a.page, far.trim())
  await letters(a.page, near)
  await p.has(b.page, near.trim())
  await p.hostCrashes(putBack)
  await settled(() => flat(a.page), (t) => t.includes('The guest wr'))
  await p.again()
  await p.ready(b.page)
  check('it goes on after it starts again', (await p.live(b.page)) && (await oneTab()), JSON.stringify([await p.share(b.page).then((s) => [s?.status, s?.message]), (await tabs(b.page)).map((t) => t.title)]))
  check('and both have it all, once', ...(await all(far.trim(), near.trim(), 'Early.', 'Host again.')))
} finally {
  await p.end()
}
