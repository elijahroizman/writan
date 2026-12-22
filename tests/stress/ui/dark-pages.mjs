// Dark pages in dark mode (src/engine/pageColors.ts): Word, PowerPoint, Excel and PDF pages are
// dark with their colors mapped, pictures and a slide's charts keep theirs, printing keeps the real colors,
// the footer's button shows the real page, light mode is untouched, and a theme sets the page.
import { join, resolve } from 'node:path'
import { launch, start, open, check, done, TMP } from './harness.mjs'

const sample = (ext) => resolve(import.meta.dirname, `../samples/dark-pages.${ext}`)
const { browser, page, logs } = await launch({ init: () => localStorage.setItem('workspace.themeMode', '"dark"') })
const view = page.locator('.view[data-active=true]')
const lum = ([r, g, b]) => {
  const [x, y, z] = [r, g, b].map((v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4))
  return 0.2126 * x + 0.7152 * y + 0.0722 * z
}
const rgb = (css) => (css.match(/\d+(\.\d+)?/g) ?? []).slice(0, 3).map(Number)
/** The page color as the browser computes it. */
const pageVar = () =>
  page.evaluate(() => {
    const probe = document.createElement('div')
    probe.style.background = 'var(--page)'
    document.body.append(probe)
    const out = getComputedStyle(probe).backgroundColor
    probe.remove()
    return out
  })
/** The computed color of the first text run whose text starts with `text`, in `root`. */
const textColor = (root, text) =>
  page.evaluate(
    ([root, text]) => {
      const span = [...document.querySelectorAll(`${root} span`)].find((s) => s.textContent?.startsWith(text))
      return span ? getComputedStyle(span).color : null
    },
    [root, text],
  )

try {
  await start(page)

  // ── Word
  await open(page, sample('docx'))
  await view.locator('.docx-page-content span').first().waitFor()
  const dark = await pageVar()
  check('the dark page is dark', lum(rgb(dark)) < 0.06, dark)
  check('Word pages are marked for dark colors', (await view.locator('.docx-content-mount[data-page-colors]').count()) === 1)
  check('a Word page is the dark page', (await view.locator('.docx-page').first().evaluate((el) => getComputedStyle(el).backgroundColor)) === dark)
  const heading = await textColor('.view[data-active=true] .docx-page-content', 'Quarterly')
  check('a dark-blue heading turns light, in its blue', lum(rgb(heading)) > 0.25 && rgb(heading)[2] > rgb(heading)[0], heading)
  const body = await textColor('.view[data-active=true] .docx-page-content', 'This report')
  check('automatic black text is the light ink', lum(rgb(body)) > 0.6, body)
  const screenHtml = await view.locator('.docx-page-content').first().innerHTML()
  check('a pale cell fill is mapped on screen', !screenHtml.includes('#fce4d6') && screenHtml.includes('background:#1f3864'))
  check('the picture keeps its own pixels', (await view.locator('.docx-page-content .im img').count()) === 1)
  await page.screenshot({ path: join(TMP, 'dark-pages-word.png') })

  // Printing draws the real colors.
  const printed = await page.evaluate(async () => {
    const originalPrint = window.print
    let snapshot = null
    window.print = () => {
      const root = document.getElementById('print-root')
      const span = [...root.querySelectorAll('span')].find((s) => s.textContent?.startsWith('Quarterly'))
      snapshot = { html: root.innerHTML, heading: span ? getComputedStyle(span).color : null, marked: !!root.querySelector('[data-page-colors]') }
    }
    try {
      const ws = window.__workspace
      await ws.getEditor(ws.useWorkspace.getState().activeId)?.print?.()
      window.dispatchEvent(new Event('afterprint'))
    } finally {
      window.print = originalPrint
    }
    return snapshot
  })
  check('printing keeps the real colors', printed?.heading === 'rgb(31, 56, 100)' && printed.html.includes('#fce4d6') && !printed.marked, JSON.stringify({ heading: printed?.heading, marked: printed?.marked }))

  // The footer's button shows the real page, and back.
  await page.getByRole('button', { name: 'Real page colors' }).click()
  await page.waitForFunction(() => !document.querySelector('.view[data-active=true] [data-page-colors]'))
  check('the real page is white', (await view.locator('.docx-page').first().evaluate((el) => getComputedStyle(el).backgroundColor)) === 'rgb(255, 255, 255)')
  check('the real page has the real heading', (await textColor('.view[data-active=true] .docx-page-content', 'Quarterly')) === 'rgb(31, 56, 100)')
  check('the real page has the real fills', (await view.locator('.docx-page-content').first().innerHTML()).includes('#fce4d6'))
  await page.getByRole('button', { name: 'Dark pages' }).click()
  await view.locator('.docx-content-mount[data-page-colors]').waitFor()
  check('the dark page comes back', (await textColor('.view[data-active=true] .docx-page-content', 'Quarterly')) === heading)
  // Settings › Appearance switches the same choice, and shows it.
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Appearance/ }).first().click()
  const setting = page.getByRole('switch', { name: 'Dark pages in dark mode' })
  check('Settings shows dark pages on', (await setting.getAttribute('aria-checked')) === 'true')
  await setting.click()
  await page.keyboard.press('Escape')
  await page.waitForFunction(() => !document.querySelector('.view[data-active=true] [data-page-colors]'))
  check('turning dark pages off in Settings shows white pages', (await view.locator('.docx-page').first().evaluate((el) => getComputedStyle(el).backgroundColor)) === 'rgb(255, 255, 255)')
  check('the footer button follows Settings', (await page.getByRole('button', { name: 'Dark pages' }).getAttribute('aria-pressed')) === 'true')
  /** How many "Dark PDF pages" commands the palette finds. */
  const pdfCommands = async () => {
    await page.keyboard.press('ControlOrMeta+k')
    const palette = page.getByRole('dialog', { name: 'Command palette' })
    await palette.waitFor()
    await page.keyboard.type('Dark PDF')
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))
    const count = await palette.getByText('Dark PDF pages').count()
    await page.keyboard.press('Escape')
    await palette.waitFor({ state: 'detached' })
    return count
  }
  check('the palette has no PDF command with dark pages off', (await pdfCommands()) === 0)
  await page.getByRole('button', { name: 'Dark pages' }).click()
  await view.locator('.docx-content-mount[data-page-colors]').waitFor()
  check('the palette has the PDF command with dark pages on', (await pdfCommands()) === 1)
  check('the document is unchanged', await page.evaluate(() => !window.__workspace.useWorkspace.getState().tabs.find((t) => t.title === 'dark-pages')?.dirty))

  // ── PowerPoint
  await open(page, sample('pptx'))
  await view.locator('.sc-stage .slide-surface span').first().waitFor()
  check('a white slide takes the dark page', (await view.locator('.sc-stage[data-page-colors]').count()) === 1)
  const title = await textColor('.view[data-active=true] .sc-stage', 'Quarterly')
  check('a slide’s dark-blue title turns light', lum(rgb(title)) > 0.25, title)
  const chart = view.locator('.sc-stage [data-id=chart]')
  check('a chart keeps its white', (await chart.evaluate((el) => getComputedStyle(el).backgroundColor)) === 'rgb(255, 255, 255)')
  check('a chart’s labels keep their real color', lum(rgb(await chart.locator('span').first().evaluate((el) => getComputedStyle(el).color))) < 0.2)
  const thumbs = view.locator('.slide-preview')
  check('a dark slide keeps its colors', (await thumbs.nth(1).getAttribute('data-page-colors')) === null && (await thumbs.nth(0).getAttribute('data-page-colors')) === '')
  await page.screenshot({ path: join(TMP, 'dark-pages-slides.png') })

  // ── Excel
  await open(page, sample('xlsx'))
  await page.waitForFunction(() => window.__sheets?.sheets.length === 1)
  await view.locator('.sg-cells span').first().waitFor()
  check('the cells are the dark page', (await view.locator('.sg-body').evaluate((el) => getComputedStyle(el).backgroundColor)) === dark)
  const cells = await view.locator('.sg-cells').innerHTML()
  check('a pale cell fill is mapped, a dark header fill kept', !cells.includes('#fce4d6') && cells.includes('#1f3864'))
  const sheetChart = view.locator('.sg-chart-svg').first()
  check('a sheet chart is the dark page', lum(rgb(await sheetChart.locator('rect').first().evaluate((el) => getComputedStyle(el).fill))) < 0.06)
  check('a sheet chart’s labels are light', lum(rgb(await sheetChart.locator('text').first().evaluate((el) => getComputedStyle(el).fill))) > 0.25)
  const bars = await view.locator('.sg-cells .rc').evaluateAll((els) => els.map((el) => el.style.background).filter((b) => b.includes('gradient')))
  check('data bars fade to a dark color', bars.length === 4 && bars.every((b) => (b.match(/rgba?\([^)]*\)/g) ?? []).every((c) => lum(rgb(c)) < 0.2)), bars[0])
  const borders = await view.locator('.sg-cells [class^=ln-]').evaluateAll((els) => els.map((el) => getComputedStyle(el)[el.className === 'ln-h' ? 'borderTopColor' : 'borderLeftColor']))
  check('white borders hide on the dark page, black ones are light', borders.some((c) => c === dark) && borders.some((c) => lum(rgb(c)) > 0.6), [...new Set(borders)].join(' '))
  await page.screenshot({ path: join(TMP, 'dark-pages-sheets.png') })

  const sheetText = await view.locator('.sg-cells span').first().elementHandle()
  await page.getByRole('button', { name: 'Real page colors' }).click()
  check('the sheet restores its pale fill', (await view.locator('.sg-cells').innerHTML()).includes('#fce4d6'))
  await page.getByRole('button', { name: 'Dark pages' }).click()
  check('the sheet remaps its fills and retains the text', !(await view.locator('.sg-cells').innerHTML()).includes('#fce4d6') && await sheetText.evaluate((el) => el.isConnected))

  // ── PDF: the worker turns the pixels over, but not the picture's.
  await open(page, sample('pdf'))
  await view.locator('.page[data-loaded=true] canvas.page-base').first().waitFor({ timeout: 20000 })
  const pixels = await view.locator('canvas.page-base').first().evaluate((c) => {
    const ctx = c.getContext('2d')
    const at = (fx, fy) => [...ctx.getImageData(Math.round(c.width * fx), Math.round(c.height * fy), 1, 1).data.slice(0, 3)]
    // A corner is paper; the picture's yellow sun is at about (0.58, 0.55) of the page. The logo
    // at the top right is a red circle whose corners are see-through (a soft mask).
    return { corner: at(0.03, 0.97), sun: at(0.585, 0.555), logoCorner: at(0.712, 0.072), logo: at(0.804, 0.1035) }
  })
  check('a PDF page is dark', lum(pixels.corner) < 0.06, JSON.stringify(pixels.corner))
  check('a PDF picture keeps its colors', pixels.sun[0] > 200 && pixels.sun[1] > 150 && pixels.sun[2] < 120, JSON.stringify(pixels.sun))
  check('the paper through a see-through PDF picture is dark', lum(pixels.logoCorner) < 0.06, JSON.stringify(pixels.logoCorner))
  check('a see-through PDF picture still shows', pixels.logo[0] > 150 && pixels.logo[0] > pixels.logo[2] + 60, JSON.stringify(pixels.logo))
  await page.screenshot({ path: join(TMP, 'dark-pages-pdf.png') })

  // Settings › Appearance › Dark PDF pages: off, PDFs are white while other documents stay dark.
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Appearance/ }).first().click()
  const pdfSetting = page.getByRole('switch', { name: 'Dark PDF pages' })
  check('Settings shows dark PDF pages on', (await pdfSetting.getAttribute('aria-checked')) === 'true')
  await page.screenshot({ path: join(TMP, 'dark-pages-pdf-setting.png') })
  await pdfSetting.click()
  await page.keyboard.press('Escape')
  await page.waitForFunction(() => !document.querySelector('.view[data-active=true] [data-page-colors]'))
  const corner = () =>
    view
      .locator('canvas.page-base')
      .first()
      .evaluate((c) => [...c.getContext('2d').getImageData(Math.round(c.width * 0.03), Math.round(c.height * 0.97), 1, 1).data.slice(0, 3)])
  await page.waitForFunction(() => {
    const c = document.querySelector('.view[data-active=true] canvas.page-base')
    return c && c.getContext('2d').getImageData(Math.round(c.width * 0.03), Math.round(c.height * 0.97), 1, 1).data[0] > 200
  })
  check('a PDF page is white with dark PDF pages off', lum(await corner()) > 0.9, JSON.stringify(await corner()))
  check('a PDF has no page button with dark PDF pages off', (await page.getByRole('button', { name: 'Real page colors' }).count()) === 0)
  await page.screenshot({ path: join(TMP, 'dark-pages-pdf-off.png') })
  await open(page, sample('docx'))
  await view.locator('.docx-content-mount[data-page-colors]').waitFor()
  check('Word pages stay dark with dark PDF pages off', (await view.locator('.docx-page').first().evaluate((el) => getComputedStyle(el).backgroundColor)) === dark)
  await page.keyboard.press('Control+Comma')
  await page.getByRole('button', { name: /Appearance/ }).first().click()
  await pdfSetting.click()
  await page.keyboard.press('Escape')
  await open(page, sample('pdf'))
  await view.locator('.pdf-pages .page[data-page-colors]').first().waitFor()

  // ── Light mode: real pages, no button.
  await page.evaluate(() => window.__workspace.useWorkspace.getState().setThemeMode('light'))
  await page.waitForFunction(() => !document.querySelector('[data-page-colors]'))
  check('light mode has no page button', (await page.getByRole('button', { name: 'Real page colors' }).count()) === 0)
  check('light mode pages are white', (await view.locator('.pdf-pages .page').first().evaluate((el) => getComputedStyle(el).backgroundColor)) === 'rgb(255, 255, 255)')
} finally {
  await browser.close()
}

// ── A theme sets the dark page.
const themed = await launch({
  init: () => {
    const theme = { id: 'night-page', name: 'Night page', accent: '#4f8cff', light: '#e6e6e6', dark: '#1c1c1c', variants: { dark: { page: '#16233a' } }, custom: true }
    localStorage.setItem('workspace.appearance', JSON.stringify({ v: 2, light: 'workspace', dark: 'night-page', custom: [theme] }))
    localStorage.setItem('workspace.themeMode', '"dark"')
  },
})
try {
  const page = themed.page
  await start(page)
  await open(page, sample('docx'))
  const view = page.locator('.view[data-active=true]')
  await view.locator('.docx-page-content span').first().waitFor()
  const color = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--page').trim())
  const shown = await view.locator('.docx-page').first().evaluate((el) => getComputedStyle(el).backgroundColor)
  check('a theme’s page color is the page', color === '#16233a' && shown === 'rgb(22, 35, 58)', `${color} ${shown}`)
} finally {
  await done(themed.browser, [...logs, ...themed.logs])
}
