// Pasting a picture into a Markdown note saves it as a file near the note and links it at the
// caret: in the folder the note's pictures are in, never over another file, and on the note's own
// computer. An unsaved note asks to be saved first. Text, and Read mode, are as they were.
// SHOTS=dir saves the screenshots for a pull request. ENGINE=webkit runs it in WebKit.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { launch, start, open, check, done, shot, dialogText } from './harness.mjs'

const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const dir = mkdtempSync(join(tmpdir(), 'writan-md-paste-'))
/** A folder with a note and `folders` in it. */
const vault = (name, text, folders = []) => {
  mkdirSync(join(dir, name))
  for (const f of folders) mkdirSync(join(dir, name, f))
  writeFileSync(join(dir, name, 'note.md'), text)
  return join(dir, name, 'note.md')
}
const TEXT = '# Note\n\nBefore  after\n'
const plain = vault('plain', TEXT)
const attached = vault('attached', TEXT, ['Attachments', 'zoo'])
const linked = vault('linked', `${TEXT}\n[a download][file] ![old][my  Pic]\n\n[file]: zip/a.png\n[my pic]: my%20pics/old.png\n`, ['attachments', 'my pics', 'zip'])
const outside = vault('outside', `${TEXT}\n![old](../attached/Attachments/old.png)\n`)
const NAME = 'pasted-2026-12-22-101112'
writeFileSync(join(dir, 'plain', `${NAME}.png`), 'someone else’s file')
const REMOTE = 'remote:k3f9x2ab:/home/eli/notes'

const { browser, context, page, logs } = await launch({
  timezoneId: 'UTC',
  init: ({ remote, text, folders }) => {
    localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: false, delay: 1 } }))
    const real = window.__TAURI_INTERNALS__.invoke
    const fake = window.__fake
    fake.files.set(`${remote}/note.md`, new TextEncoder().encode(text))
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      if (cmd === 'list_dir') return (folders[args.path] ?? []).map((name) => ({ name, path: `${args.path}/${name}`, isDir: true }))
      if (cmd === 'path_info' && args.path === `${remote}/images`) return { exists: true, isDir: true, size: 0, modifiedMs: 1 }
      return real(cmd, args, opts)
    }
  },
  initArg: {
    remote: REMOTE,
    text: TEXT,
    folders: { [join(dir, 'attached')]: ['Attachments', 'zoo'], [join(dir, 'linked')]: ['attachments', 'my pics'], [REMOTE]: ['images'] },
  },
})
await page.clock.setFixedTime(new Date('2026-12-22T10:11:12Z'))

const view = '.view[data-active="true"]'
const source = () =>
  page.evaluate(async () => {
    const ws = window.__workspace
    return new TextDecoder().decode(await ws.getEditor(ws.useWorkspace.getState().activeId).getBytes())
  })
const writes = () => page.evaluate(() => window.__fake.writes.map((w) => w.path))
const mode = async (key, name) => {
  await page.keyboard.press(`${mod}+Alt+${key}`)
  await page.waitForSelector(`${view} .md-split.mode-${name}`)
}

/** Pastes a small picture, with `text` beside it if given, straight at the editor. */
const paste = (text = {}) =>
  page.evaluate(
    async ({ view, text }) => {
      const c = document.createElement('canvas')
      c.width = 320
      c.height = 160
      const ctx = c.getContext('2d')
      ctx.fillStyle = '#2f7de1'
      ctx.fillRect(0, 0, 320, 160)
      const blob = await new Promise((resolve) => c.toBlob(resolve, 'image/png'))
      const data = new DataTransfer()
      data.items.add(new File([blob], 'image.png', { type: 'image/png' }))
      for (const [type, value] of Object.entries(text)) data.setData(type, value)
      document.querySelector(`${view} .cm-content`).dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    },
    { view, text },
  )
/** Opens a note in Edit with preview, with the caret between “Before ” and “ after”. */
async function edit(path) {
  await open(page, path)
  await page.waitForFunction((p) => { const s = window.__workspace.useWorkspace.getState(); return s.tabs.find((t) => t.id === s.activeId)?.path === p }, path)
  await page.waitForSelector(`${view} .md-preview h1`)
  await mode(2, 'split')
  await page.waitForFunction(() => document.activeElement?.closest('.md-source'))
  await caret()
}
async function caret() {
  await page.keyboard.press(`${mod}+Home`)
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('ArrowDown')
  for (let i = 0; i < 7; i++) await page.keyboard.press('ArrowRight')
}
const shown = () =>
  page
    .waitForFunction((v) => { const img = [...document.querySelectorAll(`${v} .md-preview img`)].find((i) => i.dataset.writanSrc?.includes('pasted-')); return img?.naturalWidth === 320 }, view, { timeout: 5000 })
    .then(() => true, () => false)
/** Whether the note soon links `src` where the caret was. */
async function linkedAs(src, then = ' after') {
  for (let i = 0; i < 50; i++) {
    if ((await source()).includes(`Before ![](${src})${then}`)) return true
    await page.waitForTimeout(100)
  }
  return false
}

try {
  await start(page)

  // ── Read mode takes nothing.
  await open(page, plain)
  await page.waitForSelector(`${view} .md-preview h1`)
  await paste()
  await page.waitForTimeout(500)
  check('Read mode: nothing is written or changed', (await source()) === TEXT && !(await writes()).length)

  // ── Beside the note, with the name on disk already taken. A real Ctrl+V where the clipboard can be set.
  await edit(plain)
  if (process.env.ENGINE !== 'webkit') {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'])
    await page.evaluate(async () => {
      const c = document.createElement('canvas')
      c.width = 320
      c.height = 160
      c.getContext('2d').fillRect(0, 0, 320, 160)
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': await new Promise((resolve) => c.toBlob(resolve, 'image/png')) })])
    })
    await page.keyboard.press(`${mod}+v`)
  } else await paste()
  check('the picture is linked at the caret, under a free name', await linkedAs(`${NAME}-2.png`), await source())
  check('and saved beside the note, over nothing', (await writes()).join() === join(dir, 'plain', `${NAME}-2.png`), (await writes()).join())
  check('the preview shows it', await shown())
  if (process.env.SHOTS) await shot(page, join(process.env.SHOTS, 'pasted-picture.png'), `${view} .md-split`)
  await page.keyboard.type('!')
  check('typing goes on after it', (await source()).includes(`${NAME}-2.png)! after`), await source())
  await mode(1, 'read')
  check('Read shows it', await shown())
  await mode(2, 'split')
  await page.keyboard.press(`${mod}+z`)
  await page.keyboard.press(`${mod}+z`)
  check('undo takes the link back', (await source()) === TEXT, await source())

  // ── Another paste in the same second, and one whose name is taken between the check and the write.
  await caret()
  await page.evaluate((path) => window.__fake.infoOverride.set(path, { exists: false, isDir: false, size: 0, modifiedMs: 0 }), join(dir, 'plain', `${NAME}-2.png`))
  const first = await page.evaluate((p) => window.__fake.files.get(p).length, join(dir, 'plain', `${NAME}-2.png`))
  await page.evaluate((path) => {
    // Free at the check, taken after the write is refused.
    const real = window.__TAURI_INTERNALS__.invoke
    window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) => {
      try {
        return await real(cmd, args, opts)
      } finally {
        if (cmd === 'write_file') window.__fake.infoOverride.delete(path)
      }
    }
  }, join(dir, 'plain', `${NAME}-2.png`))
  await paste()
  check('a name taken meanwhile gives the next one', await linkedAs(`${NAME}-3.png`), await source())
  check('and the first picture is untouched', (await page.evaluate((p) => window.__fake.files.get(p).length, join(dir, 'plain', `${NAME}-2.png`))) === first)

  // ── The folder pictures go in.
  await edit(attached)
  await paste()
  check('an Attachments folder is used', await linkedAs(`Attachments/${NAME}.png`), await source())
  check('and the preview shows it', await shown())
  await edit(linked)
  await paste()
  check('the folder the note’s pictures are in comes first', await linkedAs(`my%20pics/${NAME}.png`), await source())
  check('with the file in it', (await writes()).at(-1) === join(dir, 'linked', 'my pics', `${NAME}.png`), (await writes()).at(-1))
  check('and the preview shows it', await shown())
  await edit(outside)
  await paste()
  check('a folder outside the note’s own isn’t used', await linkedAs(`${NAME}.png`), await source())

  // ── A note on another computer: the picture goes there.
  const before = (await writes()).length
  await edit(`${REMOTE}/note.md`)
  await paste()
  check('a note on another computer links it', await linkedAs(`images/${NAME}.png`), await source())
  const there = (await writes()).slice(before)
  check('and the file is written there only', there.join() === `${REMOTE}/images/${NAME}.png`, there.join())
  check('and the preview shows it', await shown())

  // ── WebKitGTK's paste event leaves pictures out, so on Linux the app reads the clipboard itself.
  if (process.platform === 'linux') {
    await edit(outside)
    await page.evaluate((view) => {
      const real = window.__TAURI_INTERNALS__.invoke
      const c = document.createElement('canvas')
      c.width = 320
      c.height = 160
      window.__TAURI_INTERNALS__.invoke = async (cmd, args, opts) =>
        cmd === 'clipboard_picture' ? (window.__noPicture ? new ArrayBuffer(0) : (await new Promise((resolve) => c.toBlob(resolve, 'image/png'))).arrayBuffer()) : real(cmd, args, opts)
      window.__pasteNothing = () =>
        document.querySelector(`${view} .cm-content`).dispatchEvent(new ClipboardEvent('paste', { clipboardData: new DataTransfer(), bubbles: true, cancelable: true }))
      window.__pasteNothing()
    }, view)
    check('a paste event without the picture still pastes it', await linkedAs(`${NAME}-2.png`, ''), await source())
    const had = await source()
    await page.keyboard.press(`${mod}+a`)
    await page.evaluate(() => {
      window.__noPicture = true
      window.__pasteNothing()
    })
    await page.waitForTimeout(300)
    check('and an empty clipboard changes nothing', (await source()) === had)
  }

  // ── Text on the clipboard pastes as text, with a picture beside it or not.
  await edit(attached)
  const count = (await writes()).length
  await page.keyboard.press(`${mod}+a`)
  await paste({ 'text/plain': 'just text', 'text/html': '<p>just text</p><img src="x.png">' })
  await page.waitForTimeout(300)
  check('text with a picture pastes the text only', (await source()) === 'just text' && (await writes()).length === count, await source())

  // ── Typing over the selection while a slow computer saves the picture keeps what was typed.
  await page.keyboard.press(`${mod}+a`)
  await page.evaluate(() => (window.__fake.writeDelay = 1500))
  await paste()
  await page.keyboard.type('typed')
  await page.waitForFunction((n) => window.__fake.writes.length > n, count)
  await page.waitForTimeout(300)
  check('text typed while the picture saves is kept', /^!\[\]\(\S+\)typed$/.test(await source()), await source())
  await page.evaluate(() => (window.__fake.writeDelay = 0))
  await page.keyboard.press(`${mod}+a`)
  await page.keyboard.type('just text')

  // ── A save that fails says so and changes nothing.
  await page.evaluate(() => (window.__fake.failWrite = 'The disk is full.'))
  await paste()
  await page.waitForSelector('text=Couldn’t paste the picture')
  check('a failed save says why', (await dialogText(page))?.includes('The disk is full.'))
  check('and leaves the note alone', (await source()) === 'just text')
  await page.evaluate(() => (window.__fake.failWrite = null))
  await page.keyboard.press('Enter')

  // ── A note with no file: asks to save it first.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('md'))
  await page.waitForFunction(() => document.activeElement?.closest('.md-source'))
  await page.keyboard.press(`${mod}+End`)
  const fresh = await source()
  const saves = (await writes()).length
  await paste()
  await page.waitForSelector('text=Save this note to paste the picture')
  if (process.env.SHOTS) await shot(page, join(process.env.SHOTS, 'unsaved-note.png'), '[role=dialog], [role=alertdialog], .dialog')
  await page.getByRole('button', { name: 'Cancel' }).click()
  await page.waitForTimeout(300)
  check('cancel changes and writes nothing', (await source()) === fresh && (await writes()).length === saves)
  await page.evaluate((path) => (window.__fake.savePath = path), join(dir, 'attached', 'fresh.md'))
  await paste()
  await page.getByRole('button', { name: 'Save…' }).click()
  await page.waitForFunction((n) => window.__fake.writes.length >= n + 2, saves).catch(() => {})
  await page.waitForTimeout(300)
  const after = (await writes()).slice(saves)
  check('saving the note saves the picture near it', after.join() === [join(dir, 'attached', 'fresh.md'), join(dir, 'attached', 'Attachments', `${NAME}-3.png`)].join(), after.join())
  check('and links it', (await source()) === `${fresh}![](Attachments/${NAME}-3.png)`, await source())
  check('and typing goes on in the note', await page.evaluate(() => !!document.activeElement?.closest('.md-source')))

  // ── Save As to another folder while the picture saves: it's linked near the note's new place.
  await page.keyboard.press(`${mod}+a`)
  await page.evaluate((path) => Object.assign(window.__fake, { savePath: path, writeDelay: 2000, calls: [] }), join(dir, 'outside', 'moved.md'))
  await paste()
  await page.waitForFunction(() => window.__fake.calls.includes('write_file'))
  await page.evaluate(async () => {
    window.__fake.writeDelay = 0
    const ws = window.__workspace.useWorkspace.getState()
    await ws.save(ws.activeId, { saveAs: true })
  })
  await page.waitForFunction(() => window.__fake.calls.filter((c) => c === 'write_file').length === 3).catch(() => {})
  await page.waitForTimeout(300)
  const name = /^!\[\]\((pasted-[^/)]+)\)$/.exec(await source())?.[1]
  check('a note moved while the picture saves links it at its new place', !!name && (await writes()).at(-1) === join(dir, 'outside', name), await source())
} catch (err) {
  check('run finished', false, String(err?.stack ?? err))
} finally {
  rmSync(dir, { recursive: true, force: true })
  await done(browser, logs)
}
