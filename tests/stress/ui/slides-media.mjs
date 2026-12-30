// Videos and sounds in a presentation: added from a file, played on the slide and in the slideshow, started by
// themselves, looped and muted, and there once it's saved and opened again. The clip is recorded in the page, and a
// file made here says how PowerPoint's trims are kept. SHOTS=folder saves pictures.
import { check, done, inspectorTab, launch, settled, start } from './harness.mjs'

const shots = process.env.SHOTS
const { browser, page, logs } = await launch({ viewport: { width: 1280, height: 1000 } })
try {
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides?.length === 2)
  // About a second and a half of moving color. Chromium's builds without H.264 play what they record.
  await page.evaluate(async () => {
    const canvas = document.createElement('canvas')
    canvas.width = 320
    canvas.height = 180
    const ctx = canvas.getContext('2d')
    let n = 0
    const draw = () => {
      ctx.fillStyle = `hsl(${(n += 6) % 360} 80% 50%)`
      ctx.fillRect(0, 0, 320, 180)
    }
    draw()
    const timer = setInterval(draw, 30)
    const recorder = new MediaRecorder(canvas.captureStream(30))
    const parts = []
    recorder.ondataavailable = (e) => parts.push(e.data)
    recorder.start()
    await new Promise((r) => setTimeout(r, 1500))
    await new Promise((r) => ((recorder.onstop = r), recorder.stop()))
    clearInterval(timer)
    window.__fake.files.set('/clip.mp4', new Uint8Array(await new Blob(parts).arrayBuffer()))
    // A second of a tone, as a WAV file.
    const rate = 8000
    const wav = new DataView(new ArrayBuffer(44 + rate * 2))
    const text = (at, s) => [...s].forEach((c, i) => wav.setUint8(at + i, c.charCodeAt(0)))
    text(0, 'RIFF'), wav.setUint32(4, 36 + rate * 2, true), text(8, 'WAVEfmt '), wav.setUint32(16, 16, true), wav.setUint16(20, 1, true), wav.setUint16(22, 1, true)
    wav.setUint32(24, rate, true), wav.setUint32(28, rate * 2, true), wav.setUint16(32, 2, true), wav.setUint16(34, 16, true), text(36, 'data'), wav.setUint32(40, rate * 2, true)
    for (let i = 0; i < rate; i++) wav.setInt16(44 + i * 2, Math.sin(i / 3) * 3000, true)
    window.__fake.files.set('/tone.wav', new Uint8Array(wav.buffer))
  })
  const run = (command) => page.evaluate((cmd) => window.__slides.run(cmd), command)
  const clipOf = () => page.evaluate(() => window.__slides.elements.find((e) => e.id === window.__slides.state.frames[0])?.clip)
  const add = async (path) => {
    await page.evaluate((path) => (window.__fake.picked = path), path)
    await inspectorTab(page, 'Insert')
    await page.getByRole('button', { name: 'Media', exact: true }).click()
    await page.getByRole('button', { name: 'Video or sound file' }).click()
    return settled(clipOf, (clip) => !!clip)
  }
  const inspector = (name) => page.locator('.section').filter({ has: page.locator('.section-title', { hasText: new RegExp(`^${name}$`) }) }).first()

  const sound = await add('/tone.wav')
  check('a sound goes on the slide', sound && !sound.video && sound.length === 1000 && !sound.auto, JSON.stringify(sound))
  await run({ cmd: 'delete' })
  await run({ cmd: 'setActive', index: 1 })
  const clip = await add('/clip.mp4')
  check('a video goes on the slide, with a poster', clip?.video && !!clip.media && !clip.loops, JSON.stringify(clip))
  if (shots) await page.screenshot({ path: `${shots}/clip.png` })

  await inspector('Video').getByRole('button', { name: 'Play' }).click()
  const on = (where) => page.locator(`${where} video`)
  const moving = (where) => settled(() => on(where).evaluate((v) => v.currentTime).catch(() => 0), (t) => t > 0.2)
  check('it plays on the slide', (await moving('.sc-frame-overlay')) > 0.2)
  if (shots) await page.screenshot({ path: `${shots}/clip-playing.png` })
  await inspector('Video').getByRole('switch', { name: 'Mute' }).click()
  check('and is muted while it plays', await settled(() => on('.sc-frame-overlay').evaluate((v) => v.muted), (is) => is))
  await inspector('Video').getByRole('switch', { name: 'Mute' }).click()
  await page.getByRole('button', { name: 'Close video' }).click()

  // In the slideshow, a click starts it, and another on it pauses it.
  const show = () => page.evaluate(() => document.querySelector('.present') !== null)
  const present = async () => {
    await inspectorTab(page, 'Design')
    await page.getByRole('button', { name: 'Play from this slide' }).click()
    await settled(show, (is) => is)
  }
  await present()
  check('it waits for a click', (await on('.present').count()) === 0)
  await page.keyboard.press('ArrowRight')
  check('and plays with it', (await moving('.present')) > 0.2)
  const box = await on('.present').boundingBox()
  await page.mouse.click(box.x + 20, box.y + 20)
  check('a click on it pauses it', await settled(() => on('.present').evaluate((v) => v.paused), (is) => is))
  await page.mouse.click(box.x + 20, box.y + 20)
  check('and goes on', await settled(() => on('.present').evaluate((v) => !v.paused || v.ended), (is) => is))
  await page.keyboard.press('Escape')
  await settled(show, (is) => !is)

  await inspectorTab(page, 'Main')
  await inspector('Video').locator('select').selectOption('auto')
  await inspector('Video').getByRole('switch', { name: 'Loop' }).click()
  await inspector('Video').getByRole('switch', { name: 'Mute' }).click()
  const set = await clipOf()
  check('it’s set to start by itself, loop and be muted', set.auto && set.loops && set.muted, JSON.stringify(set))
  await present()
  check('then it plays as its slide comes up', (await moving('.present')) > 0.2)
  check('without sound, again and again', await on('.present').evaluate((v) => v.muted && v.loop))
  await page.keyboard.press('Escape')
  await settled(show, (is) => !is)

  const kept = await page.evaluate(async () => {
    const e = window.__slides
    const back = await e.constructor.open(e.save())
    back.run({ cmd: 'setActive', index: 1 })
    const found = back.elements.find((x) => x.clip).clip
    const same = back.doc.media(found.media).length === window.__fake.files.get('/clip.mp4').length
    back.dispose()
    return { ...found, same }
  })
  check('it’s all there once saved and opened again', kept.same && kept.auto && kept.loops && kept.muted, JSON.stringify(kept))
  const urls = await page.evaluate(() => document.querySelectorAll('video, audio').length)
  check('nothing goes on playing', urls === 0, String(urls))
} finally {
  await done(browser, logs)
}
