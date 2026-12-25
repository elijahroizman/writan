// The caret in Word and on a slide: it blinks while its document has the keyboard, stays shown while someone
// types, and nothing goes on once the document is left, hidden behind another tab or has a selection instead.
import { launch, start, check, done } from './harness.mjs'

const { browser, page, logs } = await launch({ tauri: false })

/** How long the caret was shown and hidden, in turn, over `ms`, and how often its element was changed. */
const watch = (caret, ms) =>
  page.evaluate(
    async ([caret, ms]) => {
      const el = document.querySelector(caret)
      const began = performance.now()
      const turns = []
      let changes = 0
      let last = began
      const observer = new MutationObserver(() => {
        const now = performance.now()
        changes++
        turns.push({ shown: el.style.visibility === 'hidden', ms: now - last })
        last = now
      })
      observer.observe(el, { attributes: true, attributeFilter: ['style'] })
      await new Promise((r) => setTimeout(r, ms))
      observer.disconnect()
      return { changes, turns }
    },
    [caret, ms],
  )

async function blinks(name, caret) {
  const { turns } = await watch(caret, 2800)
  // The first turn began before the watch did.
  const whole = turns.slice(1)
  const near = (t) => Math.abs(t.ms - (t.shown ? 578 : 472)) < 150
  check(`${name}: the caret blinks, shown a little longer than hidden`, whole.length >= 3 && whole.every(near), JSON.stringify(turns))
}

/** Whether the caret shows once `act` runs in the page just as it hides. `act` gets the field that takes the typing. */
const shownAfter = (caret, act) =>
  page.evaluate(
    async ([caret, act]) => {
      const el = document.querySelector(caret)
      await new Promise((r) => {
        const observer = new MutationObserver(() => {
          if (el.style.visibility !== 'hidden') return
          observer.disconnect()
          r()
        })
        observer.observe(el, { attributes: true, attributeFilter: ['style'] })
      })
      new Function('field', 'caret', act)(document.activeElement, el)
      await new Promise((r) => requestAnimationFrame(r))
      return getComputedStyle(document.querySelector(caret)).visibility === 'visible'
    },
    [caret, act],
  )
const RIGHT = `field.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true, cancelable: true }))`
const CLICK = `const r = caret.getBoundingClientRect(); for (const type of ['mousedown', 'mouseup']) caret.dispatchEvent(new MouseEvent(type, { clientX: r.x, clientY: r.y + r.height / 2, bubbles: true, cancelable: true, detail: 1 }))`

async function shownWhileTyping(name, caret) {
  const hidden = page.evaluate(
    async (caret) => {
      const end = performance.now() + 1500
      let hidden = 0
      while (performance.now() < end) {
        if (document.querySelector(caret)?.style.visibility === 'hidden') hidden++
        await new Promise((r) => setTimeout(r, 10))
      }
      return hidden
    },
    caret,
  )
  // Starts with the caret shown, whatever turn it was in.
  await page.keyboard.type('Typing goes on', { delay: 120 })
  const times = await hidden
  check(`${name}: the caret stays shown while someone types`, times <= 2, `${times} times hidden`)
}

try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('docx'))
  const word = '.view[data-active="true"] .wp-caret'
  await page.waitForSelector(word)
  await page.evaluate(() => window.__docxEditor.focus())
  await blinks('Word', word)
  await shownWhileTyping('Word', word)

  await page.evaluate(() => window.__docxEditor.run({ cmd: 'selectAll' }))
  check('Word: a selection has no caret', (await page.locator(word).count()) === 0)
  await page.evaluate(() => window.__docxEditor.run({ cmd: 'move', to: 'left', extend: false }))
  await blinks('Word, after a selection', word)

  await page.evaluate(() => window.__docxEditor.run({ cmd: 'move', to: 'docEnd', extend: false }))
  check('Word: an arrow key at the end shows the caret', await shownAfter(word, RIGHT))
  check('Word: the caret shows when the document loses the keyboard', await shownAfter(word, 'field.blur()'))
  check('Word: nothing goes on without the keyboard', (await watch(word, 1500)).changes === 0)

  // Behind another tab.
  await page.evaluate(() => window.__docxEditor.focus())
  const first = await page.evaluate(() => window.__workspace.useWorkspace.getState().activeId)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length)
  await page.waitForTimeout(500)
  check('Word: nothing goes on behind another tab', (await watch('.view[data-active="false"] .wp-caret', 1500)).changes === 0)

  const slide = '.view[data-active="true"] .sc-caret'
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true })
  await canvas.waitFor()
  await page.evaluate(() => {
    window.__slides.run({ cmd: 'insertTextBox' })
    window.__slides.run({ cmd: 'beginEdit', id: Number(window.__slides.elements.at(-1).id), x: null, y: null })
  })
  await canvas.focus()
  await page.waitForSelector(slide)
  await blinks('Slides', slide)
  await shownWhileTyping('Slides', slide)
  check('Slides: an arrow key at the end of the text shows the caret', await shownAfter(slide, RIGHT))
  check('Slides: a click where the caret is shows it', await shownAfter(slide, CLICK))
  check('Slides: the caret shows when the slide loses the keyboard', await shownAfter(slide, 'field.blur()'))
  check('Slides: nothing goes on without the keyboard', (await watch(slide, 1500)).changes === 0)

  await page.evaluate((id) => window.__workspace.useWorkspace.getState().activate(id), first)
  await page.waitForSelector(word)
  await blinks('Word, back from the other tab', word)
} finally {
  await done(browser, logs)
}
