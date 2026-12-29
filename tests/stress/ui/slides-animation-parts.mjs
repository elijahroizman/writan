// What goes with an animation: its sound, what becomes of the shape afterwards, and charts and diagrams that come
// in by their parts, played in the slideshow. SHOTS=dir saves screenshots.
// node tests/stress/ui/slides-animation-parts.mjs   (ENGINE=webkit for WebKit)
import { resolve } from 'node:path'
import JSZip from 'jszip'
import { launch, start, open, check, done, shot } from './harness.mjs'

const shots = process.env.SHOTS

/** A WAV file of `ms` of a quiet tone. */
function wave(ms) {
  const n = 8 * ms
  const b = Buffer.alloc(44 + n, 128)
  b.write('RIFF', 0)
  b.writeUInt32LE(36 + n, 4)
  b.write('WAVEfmt ', 8)
  b.writeUInt32LE(16, 16)
  b.writeUInt16LE(1, 20)
  b.writeUInt16LE(1, 22)
  b.writeUInt32LE(8000, 24)
  b.writeUInt32LE(8000, 28)
  b.writeUInt16LE(1, 32)
  b.writeUInt16LE(8, 34)
  b.write('data', 36)
  b.writeUInt32LE(n, 40)
  for (let i = 0; i < n; i++) b[44 + i] = 128 + Math.round(8 * Math.sin(i / 3))
  return b
}

const { browser, page, logs } = await launch()
try {
  // What's played and stopped, without needing a sound card.
  await page.addInitScript(() => {
    window.__heard = []
    HTMLMediaElement.prototype.play = function () {
      window.__heard.push(`play ${this.src.slice(0, 5)}`)
      return Promise.resolve()
    }
    HTMLMediaElement.prototype.pause = function () {
      window.__heard.push('stop')
    }
  })
  await start(page)
  await page.evaluate(() => window.__workspace.useWorkspace.getState().newDocument('pptx'))
  await page.waitForFunction(() => window.__slides?.slides.length === 2)
  const [star, box] = await page.evaluate(() => {
    const e = window.__slides
    return ['star5', 'rect'].map((preset) => {
      e.run({ cmd: 'insertShape', preset })
      return e.state.frames[0]
    })
  })
  const view = page.locator('.view[data-active="true"]')
  const section = view.locator('section.section', { has: page.locator('.section-title', { hasText: /^Animations$/ }) })
  const rows = section.locator('.act-grid.one').first().locator('.act')
  const field = (label) => section.locator('label.field', { has: page.locator('.field-label', { hasText: new RegExp(`^${label}$`) }) })
  const choose = (label, option) => field(label).locator('select').selectOption({ label: option })
  const select = (...ids) => page.evaluate((ids) => window.__slides.run({ cmd: 'selectFrames', ids: ids.map(Number) }), ids)
  const effects = () => page.evaluate(() => window.__slides.animations(window.__slides.state.active).flatMap((s) => s.effects))
  const add = async (kind) => {
    await section.getByRole('button', { name: 'Add animation' }).click()
    await page.getByRole('menuitem', { name: kind, exact: true }).click()
  }
  const present = async () => {
    await page.evaluate(() => { const w = window.__workspace; w.getEditor(w.useWorkspace.getState().activeId).actions['pptx.present']() })
    await page.locator('.present .slide-surface').first().waitFor()
    await page.waitForTimeout(300)
  }
  const leave = async () => {
    await page.keyboard.press('Escape')
    await page.locator('.present').waitFor({ state: 'detached' })
  }
  const next = async (ms = 900) => {
    await page.keyboard.press('ArrowRight')
    await page.waitForTimeout(ms)
  }
  /** Whether a shape, or `part` of it, shows in the slideshow, and the first color it's filled with. */
  const seen = (id, part) =>
    page.evaluate(([id, part]) => {
      const surface = [...document.querySelectorAll('.present .slide-surface')].at(-1)
      const el = surface.querySelector(`:scope > [data-id="${id}"]${part ? ` [data-id="${part}"]` : ''}`)
      if (!el) return null
      const style = getComputedStyle(el)
      const filled = [...el.querySelectorAll('svg.pa path, rect, .rc')].map((e) => getComputedStyle(e).fill).find((f) => f?.startsWith('rgb'))
      return { visible: style.visibility !== 'hidden', fill: filled }
    }, [String(id), part])

  // Afterwards, as a file can have it: the first turns red with the next click, and the second hides once it has played.
  await page.evaluate(async ([star, box]) => {
    const e = window.__slides
    await e.loadCommands()
    const target = '<p:tgtEl><p:spTgt/></p:tgtEl>'
    const named = (name) => `<p:attrNameLst><p:attrName>${name}</p:attrName></p:attrNameLst>`
    const follow = (rel, starts = '') => `<p:cTn dur="1" fill="hold" display="0" masterRel="${rel}" afterEffect="1">${starts}</p:cTn>${target}`
    const fade = (follows) =>
      `<p:cTn xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" presetID="10" presetClass="entr" presetSubtype="0" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn>${target}${named('style.visibility')}</p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn dur="500"/>${target}</p:cBhvr></p:animEffect></p:childTnLst><p:subTnLst>${follows}</p:subTnLst></p:cTn>`
    const dims = `<p:animClr clrSpc="rgb" dir="cw"><p:cBhvr override="childStyle">${follow('nextClick')}${named('ppt_c')}</p:cBhvr><p:to><a:srgbClr val="FF0000"/></p:to></p:animClr>`
    const hides = `<p:set><p:cBhvr>${follow('sameClick', '<p:stCondLst><p:cond evt="end" delay="0"><p:tn val="effect"/></p:cond></p:stCondLst>')}${named('style.visibility')}</p:cBhvr><p:to><p:strVal val="hidden"/></p:to></p:set>`
    e.animate(0, { do: 'add', frame: Number(star), markup: fade(dims) })
    e.animate(0, { do: 'add', frame: Number(box), markup: fade(hides) })
  }, [star, box])

  // Open a file that already plays a sound on the first effect and stops it on the second.
  await page.evaluate((bytes) => {
    const e = window.__slides
    const media = e.doc.addPicture(new Uint8Array(bytes), 'audio/wav')
    e.animate(0, { do: 'set', on: [[0, 0]], sound: { do: 'play', media, name: 'Tada.wav' } })
    e.animate(0, { do: 'set', on: [[0, 1]], sound: { do: 'stop' } })
    window.__fake.files.set('/in/Sounds.pptx', Object.assign(e.save(), { mtime: 1 }))
  }, [...wave(300)])
  await open(page, ['/in/Sounds.pptx'])
  await page.waitForFunction(() => window.__slides?.animations(0)?.[0]?.effects[1]?.sound?.do === 'stop')
  await select(star)
  await section.getByText('Plays Tada.wav').waitFor()
  check('the imported sound is shown without a sound picker', !(await field('Sound').count()))
  check('and so is what follows it', (await effects())[0].after?.color === 'FF0000' && !(await field('After').count()) && !(await field('Text').count()), JSON.stringify((await effects())[0].after))
  if (shots) await shot(page, `${shots}/slides-animation-parts-fields.png`)

  await present()
  check('nothing shows at first', !(await seen(star)).visible && !(await seen(box)).visible)
  const before = await page.evaluate(() => ((window.__heard = []), window.__heard.length))
  await next()
  const [first, heard] = [await seen(star), await page.evaluate(() => window.__heard.join())]
  check('the first comes in with its sound', first.visible && heard.startsWith('play blob:') && before === 0, `${JSON.stringify(first)} ${heard}`)
  await page.keyboard.press('ArrowRight')
  await page.waitForTimeout(150)
  check('the next click shows the second', (await seen(box)).visible)
  await page.waitForTimeout(800)
  const dimmed = await seen(star)
  check('and dims the first', dimmed.visible && dimmed.fill === 'rgb(255, 0, 0)', JSON.stringify(dimmed))
  check('the second hides once it has played', !(await seen(box)).visible)
  check('the sound was stopped', (await page.evaluate(() => window.__heard.at(-1))) === 'stop', await page.evaluate(() => window.__heard.join()))
  if (shots) await shot(page, `${shots}/slides-animation-parts-dimmed.png`)
  await page.keyboard.press('ArrowLeft')
  await page.waitForTimeout(200)
  const back = await seen(star)
  check('going back undims it', back.visible && back.fill !== 'rgb(255, 0, 0)', JSON.stringify(back))
  await leave()

  // A chart, by its parts.
  await page.evaluate(() => window.__slides.run({ cmd: 'setActive', index: 1 }))
  await page.waitForFunction(() => window.__slides.state.active === 1)
  const chart = await page.evaluate(() => (window.__slides.run({ cmd: 'insertChart', kind: 'column', grouping: 'standard' }), window.__slides.state.frames[0]))
  await add('Entrance')
  await choose('Effect', 'Wipe')
  await choose('Chart', 'By series')
  const parts = async () => (await effects()).map((e) => e.part).join()
  check('a chart can come in by series', (await parts()) === 'bg,s0,s1,s2', await parts())
  check('as one row of the list', (await rows.count()) === 1 && (await field('Chart').locator('select').inputValue()) === 'series')
  if (shots) await shot(page, `${shots}/slides-animation-parts-chart.png`)
  await present()
  const showing = async () => {
    const out = []
    for (const p of ['bg', 's0', 's1', 's2']) if ((await seen(chart, p))?.visible) out.push(p)
    return out.join()
  }
  check('its parts are hidden at first', (await showing()) === '', await showing())
  await next()
  check('what’s behind them comes first', (await showing()) === 'bg', await showing())
  await next()
  check('then a series at a time', (await showing()) === 'bg,s0', await showing())
  if (shots) await shot(page, `${shots}/slides-animation-parts-series.png`)
  await next()
  await next()
  check('until all of it shows', (await showing()) === 'bg,s0,s1,s2', await showing())
  await leave()
  await choose('Chart', 'By point in category')
  check('or a point at a time', (await effects()).length === 13 && (await parts()).startsWith('bg,s0c0,s1c0'), await parts())
  await choose('Chart', 'All at once')
  check('or whole again', (await effects()).length === 1)
  await choose('Chart', 'By category')

  // What's saved.
  const bytes = await page.evaluate(() => [...window.__slides.save()])
  const zip = await JSZip.loadAsync(Buffer.from(bytes))
  const [one, two] = await Promise.all([1, 2].map((n) => zip.file(`ppt/slides/slide${n}.xml`).async('string')))
  check('the sound is saved once', Object.keys(zip.files).filter((f) => /^ppt\/media\/.*\.wav$/.test(f)).length === 1, Object.keys(zip.files).filter((f) => f.startsWith('ppt/media')).join())
  check('with the colors and hiding', /<p:animClr[^>]*>.*FF0000/s.test(one) && /afterEffect="1"/.test(one) && /<p:sndTgt r:embed="rId\d+" name="Tada.wav"/.test(one), one.match(/<p:subTnLst>.*?<\/p:subTnLst>/gs)?.join('\n'))
  check('and how the chart builds', /<a:bldChart bld="category"/.test(two) && /bldStep="category"/.test(two))

  // A SmartArt diagram made elsewhere.
  await open(page, [resolve(import.meta.dirname, '../../../crates/office-core/src/formats/test_data/poi-SmartArt.pptx')])
  await page.waitForFunction(() => window.__slides?.elements.some((e) => e.diagram), null, { timeout: 20000 })
  const diagram = await page.evaluate(() => window.__slides.elements.find((e) => e.diagram).id)
  await select(diagram)
  await add('Entrance')
  await choose('Diagram', 'One by one')
  const each = await effects()
  check('a diagram’s shapes can come in one by one', each.length > 2 && each.every((e) => e.part && e.start === 'click') && (await rows.count()) === 1, JSON.stringify(each.map((e) => e.part)))
  await present()
  const visible = () =>
    page.evaluate((id) => {
      const surface = [...document.querySelectorAll('.present .slide-surface')].at(-1)
      return [...surface.querySelectorAll(`:scope > [data-id="${id}"] [data-id^="{"]`)].filter((e) => getComputedStyle(e).visibility === 'visible').length
    }, diagram)
  const counts = [await visible()]
  for (let i = 0; i < 2; i++) {
    await next()
    counts.push(await visible())
  }
  check('and play that way', counts.join() === '0,1,2', counts.join())
  if (shots) await shot(page, `${shots}/slides-animation-parts-diagram.png`)
  await leave()
  await choose('Diagram', 'By level')
  check('or by level', (await field('Diagram').locator('select').inputValue()) === 'level' && (await effects()).some((e) => e.start === 'with'), JSON.stringify((await effects()).map((e) => e.start)))
  await choose('Diagram', 'All at once')
  check('or whole', (await effects()).length === 1)
} finally {
  await done(browser, logs)
}
