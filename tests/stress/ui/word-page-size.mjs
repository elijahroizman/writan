// A new Word document starts on US Letter in the Letter countries and on A4 elsewhere, as Word's
// do: the system's region decides, then the time zone, then the languages. The inspector's Page
// section changes the paper and the orientation, the pages lay out again, and the saved file
// keeps the new size.
import JSZip from 'jszip'
import { BASE, check, done, launch } from './harness.mjs'

const LETTER = [12240, 15840]
const A4 = [11906, 16838]

/**
 * Stands in for the app's `system_region` command. Init scripts run in no set order, so this
 * wraps the harness's fake bridge whether it's there already or comes later.
 */
function region(code) {
  const wrap = (tauri) => {
    if (!tauri || tauri.regionWrapped) return tauri
    const invoke = tauri.invoke
    tauri.invoke = (cmd, args, opts) => (cmd === 'system_region' ? Promise.resolve(code) : invoke(cmd, args, opts))
    tauri.regionWrapped = true
    return tauri
  }
  let bridge = wrap(window.__TAURI_INTERNALS__)
  Object.defineProperty(window, '__TAURI_INTERNALS__', {
    configurable: true,
    get: () => bridge,
    set: (value) => {
      bridge = wrap(value)
    },
  })
}

async function newDocument(page) {
  await page.goto(BASE)
  await page.waitForSelector('.home', { timeout: 30000 })
  await page.getByRole('button', { name: 'New document', exact: true }).first().click()
  await page.waitForFunction(() => window.__docxEditor?.sizes.length)
  return page.evaluate(() => JSON.parse(window.__docxEditor.doc.pageSetup()))
}

const size = (setup) => [setup.pageWidthTwips, setup.pageHeightTwips]
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)

async function savedSize(page) {
  const bytes = await page.evaluate(async () => {
    const s = window.__workspace.useWorkspace.getState()
    return [...(await window.__workspace.getEditor(s.activeId).getBytes())]
  })
  const xml = await (await JSZip.loadAsync(Uint8Array.from(bytes))).file('word/document.xml').async('string')
  const pgSz = /<w:pgSz\b[^>]*\/>/.exec(xml)?.[0] ?? ''
  return { w: Number(/w:w="(\d+)"/.exec(pgSz)?.[1]), h: Number(/w:h="(\d+)"/.exec(pgSz)?.[1]), landscape: pgSz.includes('landscape') }
}

const cases = [
  { name: 'a US time zone gives Letter', timezoneId: 'America/Chicago', locale: 'en-GB', want: LETTER },
  { name: 'a Philippine time zone gives Letter', timezoneId: 'Asia/Manila', locale: 'en-US', want: LETTER },
  { name: 'a German time zone gives A4, whatever the language', timezoneId: 'Europe/Berlin', locale: 'en-US', want: A4 },
  { name: 'an old name for a US time zone gives Letter', timezoneId: 'America/Indiana/Indianapolis', locale: 'en-GB', want: LETTER },
  { name: 'Brazil gives A4', timezoneId: 'America/Sao_Paulo', locale: 'pt-BR', want: A4 },
  { name: 'no time zone goes by the language', timezoneId: 'Etc/UTC', locale: 'en-CA', want: LETTER },
  { name: 'the system region wins over the time zone', timezoneId: 'Europe/London', locale: 'en-GB', region: 'US', want: LETTER },
  { name: 'a non-Letter system region gives A4', timezoneId: 'America/New_York', locale: 'en-US', region: 'AU', want: A4 },
]

for (const c of cases) {
  const { browser, page, logs } = await launch({ timezoneId: c.timezoneId, locale: c.locale, init: c.region ? region : undefined, initArg: c.region })
  try {
    const setup = await newDocument(page)
    check(c.name, same(size(setup), c.want), JSON.stringify(setup))
    const dirty = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.find((t) => t.id === window.__workspace.useWorkspace.getState().activeId)?.dirty)
    check(`${c.name}: the new document isn't changed`, !dirty)
  } finally {
    await done(browser, logs)
  }
}

const { browser, page, logs } = await launch({ timezoneId: 'America/New_York', locale: 'en-US' })
try {
  await newDocument(page)
  const section = page.locator('section.section', { has: page.getByRole('button', { name: 'Page', exact: true }) })
  const paper = section.locator('select')
  check('the paper list is on', await paper.isEnabled())
  check('the paper list shows US Letter', (await paper.locator('option:checked').textContent()) === 'US Letter')
  const before = await page.evaluate(() => window.__docxEditor.sizes[0])
  await section.getByRole('radio', { name: 'Portrait' }).click()
  const still = await page.evaluate(() => ({ setup: JSON.parse(window.__docxEditor.doc.pageSetup()), undo: window.__docxEditor.state.canUndo }))
  check('clicking the orientation the page has changes nothing', still.setup.orientation === 'portrait' && same(size(still.setup), LETTER) && !still.undo, JSON.stringify(still))

  await paper.selectOption('a4')
  await page.waitForFunction((w) => window.__docxEditor.sizes[0][0] !== w, before[0])
  let setup = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.pageSetup()))
  check('choosing A4 changes the page', same(size(setup), A4), JSON.stringify(setup))
  const a4 = await page.evaluate(() => window.__docxEditor.sizes[0])
  check('the pages lay out again on A4', Math.abs(a4[1] / a4[0] - A4[1] / A4[0]) < 0.01, JSON.stringify(a4))

  await section.getByRole('radio', { name: 'Landscape' }).click()
  await page.waitForFunction(() => window.__docxEditor.sizes[0][0] > window.__docxEditor.sizes[0][1])
  setup = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.pageSetup()))
  check('Landscape turns the page', setup.orientation === 'landscape' && same(size(setup), [A4[1], A4[0]]), JSON.stringify(setup))
  await page.waitForTimeout(200)
  const view = await page.evaluate(() => {
    const v = document.querySelector('.docx-viewport')
    return { scroll: v.scrollWidth, client: v.clientWidth }
  })
  check('the wider page fits the view again', view.scroll <= view.client, JSON.stringify(view))
  let saved = await savedSize(page)
  check('the saved file is A4 landscape', saved.w === A4[1] && saved.h === A4[0] && saved.landscape, JSON.stringify(saved))

  await paper.selectOption('letter')
  await section.getByRole('radio', { name: 'Portrait' }).click()
  await page.waitForFunction(() => window.__docxEditor.sizes[0][0] < window.__docxEditor.sizes[0][1])
  saved = await savedSize(page)
  check('the saved file is Letter portrait again', saved.w === LETTER[0] && saved.h === LETTER[1] && !saved.landscape, JSON.stringify(saved))

  await page.evaluate(() => window.__docxEditor.run({ cmd: 'undo' }))
  setup = await page.evaluate(() => JSON.parse(window.__docxEditor.doc.pageSetup()))
  check('undo puts the orientation back', setup.orientation === 'landscape', JSON.stringify(setup))
} finally {
  await done(browser, logs)
}
