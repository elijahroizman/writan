// Presenter view: the slideshow in a window of its own on a second screen, with the notes, a timer
// and the next slide in Writan's; and all of it in one window with one screen. Playwright's popup
// stands in for the window src-tauri/src/audience.rs puts on the second screen.
import { check, done, launch, start } from './harness.mjs'

const { browser, context, page, logs } = await launch({ viewport: { width: 1280, height: 800 } })
const presenter = page.getByRole('dialog', { name: 'Presenter view' })
const notes = page.locator('.presenter-notes')
const count = page.locator('.presenter-count')
const next = page.locator('.presenter-next .slide-surface')
const showing = (where) => where.evaluate(() => [...document.querySelectorAll('.present .slide-surface')].at(-1)?.textContent)

/** Starts presenter view with its key, and answers the second screen's window. */
async function twoScreens() {
  const opened = context.waitForEvent('page')
  await page.keyboard.press('Alt+F5')
  const audience = await opened
  await audience.locator('.present .slide-surface').first().waitFor()
  return audience
}

try {
  await start(page)
  // While requests are routed, Playwright holds the ones a blank popup makes in Chromium: its fonts never load.
  await context.unrouteAll()
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  await page.evaluate(async () => {
    const e = window.__slides
    await e.applyTheme('Grove')
    e.run({ cmd: 'addSlide', after: 1, layout: null })
    // Text in a style nothing else has, first drawn once the show is on.
    e.run({ cmd: 'insertTextBox' })
    e.run({ cmd: 'insertText', text: 'Only here' })
    e.run({ cmd: 'selectAllText' })
    e.run({ cmd: 'textStyle', patch: { fontSize: 61, color: '#c01020', italic: true } })
    e.run({ cmd: 'endEdit' })
    e.run({ cmd: 'notes', index: 0, text: 'Say hello first' })
    e.run({ cmd: 'notes', index: 1, text: 'Then the numbers' })
    e.run({ cmd: 'setActive', index: 0 })
    e.drawn.clear()
  })
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true })
  await canvas.focus()

  // ── Two screens
  let audience = await twoScreens()
  await presenter.waitFor()
  check('the slide shows on the second screen', (await showing(audience))?.includes('Presentation title'), await showing(audience))
  check('presenter view has its notes and place', (await notes.textContent()) === 'Say hello first' && (await count.textContent()) === '1 / 3')
  check('and the next slide', (await next.textContent()).includes('Slide title'), await next.textContent())
  check('nothing for the presenter shows on the second screen', (await audience.locator('.presenter, .present-hud').count()) === 0)
  if (process.env.SHOTS) {
    await page.waitForTimeout(400)
    await page.screenshot({ path: `${process.env.SHOTS}/presenter.png` })
    await audience.screenshot({ path: `${process.env.SHOTS}/audience.png` })
  }

  await page.keyboard.press('ArrowRight')
  await audience.waitForFunction(() => document.querySelector('.present')?.textContent.includes('Slide title'))
  await page.waitForFunction(() => document.querySelector('.presenter-notes')?.textContent === 'Then the numbers')
  check('a key in Writan’s window turns the slide on both', (await count.textContent()) === '2 / 3')
  await audience.locator('.present').click({ position: { x: 40, y: 40 } })
  await audience.waitForFunction(() => document.querySelector('.present')?.textContent.includes('Only here'))
  const look = await audience.evaluate(() => {
    const s = getComputedStyle([...document.querySelectorAll('.present span')].find((x) => x.textContent.startsWith('Only')))
    return { color: s.color, italic: s.fontStyle, size: Math.round(parseFloat(s.fontSize)) }
  })
  check('a click there does too, and text in a new style looks right', look.color === 'rgb(192, 16, 32)' && look.italic === 'italic' && look.size === 81, JSON.stringify(look))
  await presenter.getByText('This is the last slide').waitFor()
  check('the last slide has no next one, and says when it has no notes', (await notes.textContent()) === 'No notes on this slide')
  await audience.keyboard.press('ArrowLeft')
  await page.waitForFunction(() => document.querySelector('.presenter-count')?.textContent === '2 / 3')
  check('keys work in the second window as well', true)
  await page.locator('.presenter-current .slide-preview').click()
  await page.waitForFunction(() => document.querySelector('.presenter-count')?.textContent === '3 / 3')
  check('so does a click on the presenter’s slide', true)
  await page.keyboard.press('ArrowLeft')

  // A web view can load the blank page again after it's been drawn in (WebKitGTK does).
  await page.evaluate(() => window.open('', 'writan-audience').location.replace('about:blank?again'))
  await audience.waitForFunction(() => location.search === '?again' && document.querySelector('.present')?.textContent.includes('Slide title') && document.querySelector('.audience').style.visibility === '')
  await audience.keyboard.press('ArrowRight')
  await audience.waitForFunction(() => document.querySelector('.present')?.textContent.includes('Only here'))
  const again = await audience.evaluate(() => getComputedStyle([...document.querySelectorAll('.present span')].find((x) => x.textContent.startsWith('Only'))).color)
  check('a second window that loads again gets the slides back, styles and keys too', again === 'rgb(192, 16, 32)', again)
  await page.keyboard.press('ArrowLeft')

  // The timer.
  const timer = presenter.getByRole('timer')
  await page.waitForFunction(() => document.querySelector('[role=timer]').textContent !== '00:00')
  await presenter.getByRole('button', { name: 'Pause the timer' }).click()
  const paused = await timer.textContent()
  await page.waitForTimeout(1200)
  check('the timer counts and pauses', (await timer.textContent()) === paused, paused)
  await presenter.getByRole('button', { name: 'Start the timer over' }).click()
  check('and starts over', (await timer.textContent()) === '00:00')
  await page.keyboard.press('Space')
  await page.waitForFunction(() => document.querySelector('.presenter-count')?.textContent === '3 / 3')
  check('Space still turns the slide after a button is clicked', true)

  // The second screen goes away.
  await audience.close()
  await presenter.locator('.present .slide-surface').first().waitFor()
  check('without the second window the show goes on beside the notes', (await count.textContent()) === '3 / 3' && (await showing(page))?.includes('Only here'))
  await page.keyboard.press('Escape')
  await presenter.waitFor({ state: 'detached' })
  check('Esc ends it on the slide it was at', (await page.evaluate(() => window.__slides.state.active)) === 2)
  check('and the editor has the keyboard again', await canvas.evaluate((el) => document.activeElement === el))

  audience = await twoScreens()
  const closed = audience.waitForEvent('close')
  await presenter.getByRole('button', { name: 'End show' }).click()
  await closed
  check('ending the show closes the second window', (await page.locator('.present, .presenter').count()) === 0)
  audience = await twoScreens()
  const unplugged = audience.waitForEvent('close')
  await page.evaluate(() => {
    const { invoke } = window.__TAURI_INTERNALS__
    window.__TAURI_INTERNALS__.invoke = (cmd, ...rest) => (cmd === 'plugin:window|available_monitors' ? Promise.resolve([{}]) : invoke(cmd, ...rest))
    window.__plug = () => (window.__TAURI_INTERNALS__.invoke = invoke)
  })
  await unplugged
  await presenter.locator('.present .slide-surface').first().waitFor()
  check('unplugging the second screen brings the show back beside the notes', true)
  await page.evaluate(() => window.__plug())
  await page.keyboard.press('Escape')
  await presenter.waitFor({ state: 'detached' })
  audience = await twoScreens()
  const gone = audience.waitForEvent('close')
  await page.evaluate(() => { const w = window.__workspace.useWorkspace.getState(); w.markDirty(w.activeId, false); void w.closeTab(w.activeId) })
  await gone
  check('so does closing the presentation', true)

  // ── One screen: the app refuses the window.
  await page.evaluate(() => {
    window.open = () => null
    window.__workspace.useWorkspace.getState().newDocument('pptx')
  })
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  await canvas.waitFor()
  await canvas.focus()
  await page.keyboard.press('F5')
  await page.locator('.present').waitFor()
  check('F5 shows only the slide', (await presenter.count()) === 0)
  await page.keyboard.press('s')
  await presenter.waitFor()
  const area = await page.locator('.presenter-current > .present').boundingBox()
  check('S brings the notes and the next slide beside it', area.width > 500 && area.width < 1000 && (await next.count()) === 1, JSON.stringify(area))
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/one-screen.png` })
  await page.locator('.presenter-current > .present').click()
  await page.waitForFunction(() => document.querySelector('.presenter-count')?.textContent === '2 / 2')
  check('a click on the slide turns it', (await showing(page))?.includes('Slide title'))
  await page.keyboard.press('s')
  await presenter.waitFor({ state: 'detached' })
  check('S goes back to only the slide, at the same place', (await page.locator('.present-hud').textContent()).startsWith('2 / 2'))
  await page.keyboard.press('Alt+F5')
  await presenter.waitFor()
  await presenter.getByRole('button', { name: 'Pause the timer' }).click()
  const held = await presenter.getByRole('timer').textContent()
  await page.keyboard.press('s')
  await presenter.waitFor({ state: 'detached' })
  await page.waitForTimeout(1100)
  await page.keyboard.press('s')
  check('presenter view’s own key works in the show, and the timer keeps its pause', (await presenter.getByRole('timer').textContent()) === held, held)
  await page.keyboard.press('Escape')
  await page.locator('.present').waitFor({ state: 'detached' })
  await page.getByRole('button', { name: 'Presenter view' }).click()
  await presenter.waitFor()
  check('the inspector starts it too', true)
  const place = await count.textContent()
  await page.keyboard.press('Control+k')
  await page.locator('input:focus').waitFor()
  await page.keyboard.type('sp')
  check('typing in the command palette doesn’t reach the show', (await page.evaluate(() => document.activeElement.value)) === 'sp' && (await presenter.count()) === 1 && (await count.textContent()) === place, place)
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+1')
  await presenter.waitFor({ state: 'detached' })
  check('going to another tab ends the show', true)
} finally {
  await done(browser, logs)
}
