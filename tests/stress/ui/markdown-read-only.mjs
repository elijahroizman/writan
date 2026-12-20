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

  // ── 3. What a reader still does.
  const top0 = await page.$eval(preview, (el) => el.scrollTop)
  await page.locator(`${preview} h1`).click()
  await page.keyboard.press('PageDown')
  await page.waitForTimeout(300)
  check('PageDown scrolls the note', (await page.$eval(preview, (el) => el.scrollTop)) > top0)
  await page.keyboard.press('Home')
  await page.waitForTimeout(300)

  await page.locator(`${preview} p`).first().click({ clickCount: 3 })
  const selected = await page.evaluate(() => window.getSelection()?.toString())
  check('text in Read mode can be selected', selected?.trim() === 'The first paragraph.', JSON.stringify(selected))
  if (process.env.ENGINE !== 'webkit') {
    await page.keyboard.press(`${mod}+c`)
    const copied = await page.evaluate(() => navigator.clipboard.readText())
    check('and copied', copied.trim() === 'The first paragraph.', JSON.stringify(copied))
  }

  await page.keyboard.press(`${mod}+f`)
  const find = page.locator('.view[data-active=true] .find-bar input')
  await find.waitFor()
  await find.fill('Paragraph 33')
  await page.waitForTimeout(300)
  const count = await page.locator('.view[data-active=true] .find-bar .count').textContent()
  check('Find works in Read mode', count === '1 of 1', JSON.stringify(count))
  await page.locator('.view[data-active=true] .find-bar button[aria-label^="Close"]').click()
  s = await state()
  check('Find leaves the note unchanged', s.text === original && !s.dirty && s.writes === 0)

  // ── 4. Read to Edit keeps the place: scroll to Section 30, then switch.
  await page.$eval(`${preview} h2#section-30`, (h) => {
    const p = h.closest('.md-preview')
    p.scrollTop = h.offsetTop - 10
  })
  await page.waitForTimeout(200)
  await page.keyboard.press(`${mod}+e`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-split'))
  await page.waitForTimeout(600)
  const place = await page.evaluate(() => {
    const view = document.querySelector('.view[data-active=true]')
    const source = view.querySelector('.md-source .cm-scroller').getBoundingClientRect()
    const firstLine = [...view.querySelectorAll('.md-source .cm-line')].find((l) => l.textContent && l.getBoundingClientRect().top >= source.top)
    const p = view.querySelector('.md-preview')
    const h = view.querySelector('.md-preview h2#section-30')
    return { sourceTop: firstLine?.textContent ?? '', previewOffset: h.getBoundingClientRect().top - p.getBoundingClientRect().top }
  })
  check('Edit opens the source at the heading you were reading', /Section (29|30)\b/.test(place.sourceTop), JSON.stringify(place))
  check('and the preview stays there', place.previewOffset > -60 && place.previewOffset < 200, JSON.stringify(place))

  // ── 5. Edit views still edit and save, so the checks above could see a save.
  await page.keyboard.type('Typed. ')
  await page.waitForFunction((path) => window.__fake.writes.some((w) => w.path === path), mdPath, { timeout: 8000 }).catch(() => {})
  s = await state()
  check('typing in Edit with preview changes the note', s.text !== original && s.text.includes('Typed. '), JSON.stringify(s.text.slice(0, 60)))
  check('and autosaves it', s.writes > 0, JSON.stringify(s))
  check('the cursor starts at the place you were reading', /Typed\. ## Section (29|30)\n/.test(s.text), JSON.stringify(s.text.slice(s.text.indexOf('Typed. ') - 30, s.text.indexOf('Typed. ') + 30)))

  // ── 6. Edit source to Read keeps the place too.
  await page.keyboard.press(`${mod}+Alt+3`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-write'))
  await scrollSourceTo('## Section 12')
  await page.keyboard.press(`${mod}+Alt+1`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-read'))
  await page.waitForTimeout(600)
  const back = await page.$eval(`${preview} h2#section-12`, (h) => h.getBoundingClientRect().top - h.closest('.md-preview').getBoundingClientRect().top)
  check('Read opens the preview where the source was', back > -60 && back < 200, String(back))
  s = await state()
  check('and takes no typing again', !s.focusInSource, JSON.stringify(s.focusInSource))

  // ── 7. The same on a long note whose preview renders in the worker, after an edit that moves
  // everything down: the preview lands where the source is once the new render arrives.
  await open(page, longPath)
  // Writan's web view on macOS and Linux is WebKit, which doesn't keep the view in place when
  // content grows above it. Chromium does, which would hide a late render, so turn that off.
  await page.addStyleTag({ content: '.md-preview { overflow-anchor: none; }' })
  await page.waitForSelector(`${preview} h2#part-60`)
  // With the outline closed, Edit source doesn't render the preview, so Read renders it anew.
  await page.evaluate(() => {
    const ws = window.__workspace.useWorkspace.getState()
    if (ws.leftOpen.md) ws.toggleLeft('md')
  })
  await page.keyboard.press(`${mod}+Alt+3`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-write'))
  await page.waitForFunction(() => document.activeElement?.closest('.md-source'))
  await page.keyboard.press(`${mod}+Home`)
  await page.keyboard.insertText(Array.from({ length: 150 }, (_, i) => `Inserted line ${i + 1}.\n\n`).join(''))
  await scrollSourceTo('## Part 40')
  // A slow computer: the worker's render arrives a few frames after Read shows.
  await page.evaluate(() => {
    const post = Worker.prototype.postMessage
    let sent = 0
    window.__restoreWorker = () => {
      Worker.prototype.postMessage = post
      return sent
    }
    Worker.prototype.postMessage = function (...args) {
      sent++
      setTimeout(() => post.apply(this, args), 300)
    }
  })
  await page.keyboard.press(`${mod}+Alt+1`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-read'))
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-preview')?.textContent.includes('Inserted line 150.'), null, { timeout: 15000 })
  await page.waitForTimeout(800)
  const renders = await page.evaluate(() => window.__restoreWorker())
  const longBack = await page.$eval(`${preview} h2#part-40`, (h) => h.getBoundingClientRect().top - h.closest('.md-preview').getBoundingClientRect().top)
  check('Read renders the long note in the worker', renders > 0, String(renders))
  check('a long note opens in Read where the source was, after the worker renders', longBack > -60 && longBack < 200, String(longBack))

  // ── 8. Leaving Read before that render arrives: the Edit view opens at the source's place,
  // and the late render doesn't move it.
  await page.keyboard.press(`${mod}+Alt+3`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-write'))
  await page.keyboard.press(`${mod}+Home`)
  await page.keyboard.insertText(Array.from({ length: 150 }, (_, i) => `More line ${i + 1}.\n\n`).join(''))
  await scrollSourceTo('## Part 20')
  await page.evaluate(() => {
    const post = Worker.prototype.postMessage
    window.__restoreWorker = () => (Worker.prototype.postMessage = post)
    Worker.prototype.postMessage = function (...args) {
      setTimeout(() => post.apply(this, args), 300)
    }
  })
  await page.keyboard.press(`${mod}+Alt+1`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-read'))
  await page.keyboard.press(`${mod}+Alt+2`)
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-split.mode-split'))
  await page.waitForFunction(() => document.querySelector('.view[data-active=true] .md-preview')?.textContent.includes('More line 150.'), null, { timeout: 15000 })
  await page.waitForTimeout(800)
  await page.evaluate(() => window.__restoreWorker())
  const quick = await page.evaluate(() => {
    const view = document.querySelector('.view[data-active=true]')
    const source = view.querySelector('.md-source .cm-scroller').getBoundingClientRect()
    const heading = [...view.querySelectorAll('.md-source .cm-line')].find((l) => l.textContent === '## Part 20')
    return heading ? heading.getBoundingClientRect().top - source.top : null
  })
  // The source opens at Part 20 or the paragraph just above it.
  check('switching away before the render arrives keeps the source’s place', quick !== null && quick > -10 && quick < 320, String(quick))
} finally {
  rmSync(dir, { recursive: true, force: true })
}
await done(browser, logs)
