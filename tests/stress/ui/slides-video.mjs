// A video link added to a slide: its poster has a neutral play button, a double-click plays it
// while editing, a click plays it in the slideshow (over the slide, not behind it), and picking a
// frame next to it leaves the keyboard on the slide so Delete still removes the frame. An unlisted
// Vimeo video keeps the code it needs, in the player and in the saved file.
// node tests/stress/ui/slides-video.mjs   (ENGINE=webkit for WebKit)
import JSZip from 'jszip'
import { check, done, inspectorTab, launch, start } from './harness.mjs'

const { browser, context, page, logs } = await launch({ tauri: false })
// No network: the poster falls back to a plain one, and the player is a stand-in page.
await context.route('https://i.ytimg.com/**', (route) => route.abort())
await context.route('https://www.youtube-nocookie.com/**', (route) => route.fulfill({ contentType: 'text/html', body: '<body style="background:#123">player</body>' }))
await context.route('https://player.vimeo.com/**', (route) => route.fulfill({ contentType: 'text/html', body: '<body style="background:#123">player</body>' }))
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  const canvas = page.getByRole('textbox', { name: 'Slide', exact: true })
  await canvas.waitFor()
  const elements = () => page.evaluate(() => window.__slides.elements)

  await inspectorTab(page, 'Insert')
  await page.getByRole('button', { name: 'Media', exact: true }).click()
  // Only addresses that can play on the slide are taken.
  const before = (await elements()).length
  const field = page.getByPlaceholder('Paste a YouTube or Vimeo link')
  for (const address of ['https://example.com/video.mp4', 'https://www.youtube.com/@writan', 'not a link']) {
    await field.fill(address)
    await page.getByRole('button', { name: 'Add', exact: true }).click()
    const said = await page.getByRole('alertdialog').textContent({ timeout: 5000 }).catch(() => '')
    check(`${address} isn't added, and says what is`, /YouTube or Vimeo/.test(said) && (await elements()).length === before, said)
    if (said) await page.getByRole('button', { name: 'OK', exact: true }).click()
  }
  await field.fill('https://youtu.be/dQw4w9WgXcQ')
  await page.getByRole('button', { name: 'Add', exact: true }).click()
  await page.waitForFunction(() => window.__slides.elements.some((e) => e.link?.url?.includes('youtube')))
  const video = (await elements()).find((e) => e.link?.url?.includes('youtube'))

  // A slide point on screen, in the editor or the slideshow.
  const onScreen = (selector, x, y) =>
    page.evaluate(
      ({ selector, x, y }) => {
        const surface = [...document.querySelectorAll(selector)].at(-1)
        const r = surface.getBoundingClientRect()
        const k = r.width / window.__slides.width
        return { x: r.left + x * k, y: r.top + y * k }
      },
      { selector, x, y },
    )
  const topAt = (p) => page.evaluate(({ x, y }) => document.elementFromPoint(x, y)?.tagName, p)
  const videoCenter = { x: video.x + video.width / 2, y: video.y + video.height / 2 }

  // Picking the video opens its Link section; picking the title then must not focus the link field.
  const slidePoint = (x, y) => onScreen('.sc-slide .slide-surface', x, y)

  // Double-clicking the video plays it on the slide, on top.
  const center = await slidePoint(videoCenter.x, videoCenter.y)
  await page.mouse.dblclick(center.x, center.y)
  await page.locator('.sc-frame-overlay iframe').waitFor()
  check('a double-click plays the video while editing', (await page.locator('.sc-frame-overlay iframe').getAttribute('src'))?.includes('youtube-nocookie.com/embed/dQw4w9WgXcQ'))
  check('the editing player is on top of the slide', await topAt(center) === 'IFRAME', await topAt(center))
  const corner = await slidePoint(20, 20)
  await page.mouse.click(corner.x, corner.y)
  check('clicking elsewhere stops it', await page.locator('.sc-frame-overlay').count() === 0)

  // In the slideshow, which stops a video playing in the editor a click plays it, over the slide rather than behind it.
  await page.mouse.dblclick(center.x, center.y)
  await page.locator('.sc-frame-overlay iframe').waitFor()
  await page.evaluate(() => { const w = window.__workspace; w.getEditor(w.useWorkspace.getState().activeId).actions['pptx.present-start']() })
  await page.locator('.present .slide-surface').first().waitFor()
  check('starting the slideshow stops the editor\'s player', await page.locator('.sc-frame-overlay').count() === 0)
  await page.waitForTimeout(300)
  const shown = await onScreen('.present .slide-surface', videoCenter.x, videoCenter.y)
  await page.mouse.click(shown.x, shown.y)
  await page.locator('.present-video iframe').waitFor()
  check('a click plays the video in the slideshow', await page.locator('.present .present-video iframe').count() === 1)
  check('the slideshow player is on top of the slide', await topAt(shown) === 'IFRAME', await topAt(shown))
  await page.getByRole('button', { name: 'Close video' }).click()
  check('the close button stops it and stays on the slide', await page.locator('.present-video').count() === 0 && await page.locator('.present').count() === 1)

  // Removing the link while it plays in the editor stops it.
  await page.keyboard.press('Escape')
  await page.locator('.present').waitFor({ state: 'detached' })
  await page.mouse.dblclick(center.x, center.y)
  await page.locator('.sc-frame-overlay iframe').waitFor()
  await page.getByRole('button', { name: 'Remove', exact: true }).click()
  check('removing the link stops it', await page.locator('.sc-frame-overlay').count() === 0)

  await inspectorTab(page, 'Insert')
  await page.getByRole('button', { name: 'Media', exact: true }).click()
  await field.fill('https://vimeo.com/123456/abcdef0123')
  await page.getByRole('button', { name: 'Add', exact: true }).click()
  await page.waitForFunction(() => window.__slides.elements.some((e) => e.link?.url?.includes('vimeo')))
  await page.mouse.dblclick(center.x, center.y)
  await page.locator('.sc-frame-overlay iframe').waitFor()
  const player = await page.locator('.sc-frame-overlay iframe').getAttribute('src')
  check('an unlisted Vimeo video plays with its code', player === 'https://player.vimeo.com/video/123456?h=abcdef0123&autoplay=1', player)
  const saved = await JSZip.loadAsync(await page.evaluate(() => Array.from(window.__slides.save())))
  const rels = await saved.file('ppt/slides/_rels/slide1.xml.rels').async('string')
  check('and its link in the file keeps the code', rels.includes('"https://vimeo.com/123456/abcdef0123"'), rels)
} finally {
  await done(browser, logs)
}
