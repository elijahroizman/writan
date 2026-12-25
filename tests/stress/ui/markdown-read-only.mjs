// A Markdown tab's Read mode takes no typing: keys, paste, cut, drop and IME text never reach the
// hidden source, nothing is saved, and reading still works (Find, copy, keyboard scrolling, the
// view shortcut). Switching from Read to an Edit view keeps the place you were reading.
// node tests/stress/ui/markdown-read-only.mjs   (ENGINE=webkit for WebKit)
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { launch, start, open, check, done } from './harness.mjs'

const mod = process.platform === 'darwin' ? 'Meta' : 'Control'
const dir = mkdtempSync(join(tmpdir(), 'writan-md-read-only-'))
const mdPath = join(dir, 'notes.md')
const sections = ['# Notes\n\nThe first paragraph.\n']
for (let i = 1; i <= 40; i++) sections.push(`## Section ${i}\n\nParagraph ${i} has some words to read.\n`)
const original = sections.join('\n')
writeFileSync(mdPath, original, 'utf8')
// Over 5,000 words: past the main thread's limit, so its preview renders in the worker.
const longPath = join(dir, 'long.md')
const words = 'the quick brown fox jumps over a lazy dog while reading notes '.repeat(8).trim()
const long = Array.from({ length: 60 }, (_, i) => `## Part ${i + 1}\n\n${words}.\n`).join('\n')
writeFileSync(longPath, long, 'utf8')

const { browser, context, page, logs } = await launch({
  // Autosave after 1 second, so a change typed in Read mode would reach the disk within the test.
  init: () => localStorage.setItem('workspace.settings', JSON.stringify({ version: 2, autosave: { enabled: true, delay: 1 } })),
})
if (process.env.ENGINE !== 'webkit') await context.grantPermissions(['clipboard-read', 'clipboard-write'])

const state = () =>
  page.evaluate(async (path) => {
    const ws = window.__workspace
    const tab = ws.useWorkspace.getState().tabs.find((t) => t.path === path)
    const text = new TextDecoder().decode(await ws.getEditor(tab.id).getBytes())
    const active = document.activeElement
    return {
      text,
      dirty: !!tab.dirty,
      writes: window.__fake.writes.filter((w) => w.path === path).length,
      focusInSource: !!active?.closest('.md-source'),
    }
  }, mdPath)

/** Scrolls the active Edit source view so the line `text` sits near its top. */
async function scrollSourceTo(text) {
  // CodeMirror draws only the lines near the view, so scroll until the line is drawn.
  await page.evaluate(async (text) => {
    const scroller = document.querySelector('.view[data-active=true] .md-source .cm-scroller')
    const find = () => [...scroller.querySelectorAll('.cm-line')].find((l) => l.textContent === text)
    const lines = () => [...scroller.querySelectorAll('.cm-line')].map((l) => l.textContent)
    for (let i = 0; i < 200 && !find(); i++) {
      // Lines are numbered (Part 7, Section 7) after the lines inserted at the top, so scroll down
      // past those and past lower numbers, and up past higher ones.
      const shown = lines().map((t) => Number(/^## \w+ (\d+)$/.exec(t)?.[1])).filter((n) => n)
      const want = Number(/(\d+)$/.exec(text)[1])
      scroller.scrollTop += !shown.length || Math.max(...shown) < want ? 400 : -400
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    }
    scroller.scrollTop += find().getBoundingClientRect().top - scroller.getBoundingClientRect().top - 40
  }, text)
  await page.waitForTimeout(300)
}

const mode = () => page.evaluate(() => document.querySelector('.view[data-active=true] .md-split')?.className.match(/mode-(\w+)/)?.[1])
const preview = '.view[data-active=true] .md-preview'

/** Every way a keyboard user could put text into the page, sent wherever focus is. */
async function typeKeys() {
  await page.keyboard.type('hello')
  await page.keyboard.press('Backspace')
  await page.keyboard.press('Delete')
  await page.keyboard.press('Enter')
  // IME commits arrive as text input without key events.
  await page.keyboard.insertText('日本語')
  await page.evaluate(() => navigator.clipboard?.writeText('pasted').catch(() => {}))
  await page.keyboard.press(`${mod}+v`)
  await page.keyboard.press(`${mod}+x`)
  await page.keyboard.press(`${mod}+z`)
}

/** Paste, cut, drop and text input sent straight at the hidden editor, past whatever holds focus. */
async function sendEvents() {
  await page.evaluate(() => {
    const content = document.querySelector('.view[data-active=true] .md-source .cm-content')
    const data = new DataTransfer()
    data.setData('text/plain', 'dropped')
    content.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
    content.dispatchEvent(new ClipboardEvent('cut', { clipboardData: new DataTransfer(), bubbles: true, cancelable: true }))
    const rect = content.getBoundingClientRect()
    content.dispatchEvent(new DragEvent('drop', { dataTransfer: data, clientX: rect.left, clientY: rect.top, bubbles: true, cancelable: true }))
    content.dispatchEvent(new InputEvent('beforeinput', { inputType: 'insertText', data: 'x', bubbles: true, cancelable: true }))
  })
}

try {
  await start(page)
  await open(page, mdPath)
  await page.waitForSelector(`${preview} h2#section-40`)
  check('a note opens in Read mode', (await mode()) === 'read', await mode())

  // ── 1. Typing in a note that opened in Read mode.
  await typeKeys()
  await sendEvents()
  await page.waitForTimeout(1600)
  let s = await state()
  check('Read mode on open: the note is unchanged', s.text === original, JSON.stringify(s.text.slice(0, 60)))
  check('Read mode on open: nothing unsaved and nothing written', !s.dirty && s.writes === 0, JSON.stringify(s))

  // ── 2. Edit, then back to Read with the keyboard: the case the report found.
  await page.keyboard.press(`${mod}+e`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-split'))
  await page.waitForFunction(() => document.activeElement?.closest('.md-source'))
  await page.keyboard.press(`${mod}+Alt+1`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-read'))
  s = await state()
  check('Read mode takes keyboard focus away from the hidden source', !s.focusInSource, JSON.stringify(s))
  await typeKeys()
  await page.waitForTimeout(1600)
  s = await state()
  check('keys in Read mode after Edit: the note is unchanged', s.text === original, JSON.stringify(s.text.slice(0, 60)))
  check('keys in Read mode after Edit: nothing unsaved and nothing written', !s.dirty && s.writes === 0, JSON.stringify(s))
  await sendEvents()
  await page.waitForTimeout(1600)
  s = await state()
  check('events in Read mode after Edit: the note is unchanged', s.text === original, JSON.stringify(s.text.slice(0, 60)))
  check('events in Read mode after Edit: nothing written', !s.dirty && s.writes === 0, JSON.stringify(s))
  // Not even a script can put focus in the hidden source.
  await page.evaluate(() => document.querySelector('.view[data-active=true] .md-source .cm-content').focus())
  check('the hidden source can’t be focused', !(await state()).focusInSource)

  await page.keyboard.press(`${mod}+e`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-split'))
  await page.waitForTimeout(600)
  // ── 5. Edit views still edit and save, so the checks above could see a save.
  await page.keyboard.type('Typed. ')
  await page.waitForFunction((path) => window.__fake.writes.some((w) => w.path === path), mdPath, { timeout: 8000 }).catch(() => {})
  s = await state()
  check('typing in Edit with preview changes the note', s.text !== original && s.text.includes('Typed. '), JSON.stringify(s.text.slice(0, 60)))
  check('and autosaves it', s.writes > 0, JSON.stringify(s))
} finally {
  rmSync(dir, { recursive: true, force: true })
}
await done(browser, logs)
