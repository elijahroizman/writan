// CPU profile of opening one file, for finding where open time goes.
//   WRITAN_URL=http://127.0.0.1:4173/ node tests/stress/perf/profile.mjs <file> [--out=profile.cpuprofile]
// Prints the functions with the most self time and the wall-clock phases of the open. It waits
// for the file's first content to draw, so a blank document (no text, no cells) never counts as open.
import { writeFileSync } from 'node:fs'
import { launch, open } from '../ui/harness.mjs'

const file = process.argv.slice(2).find((a) => !a.startsWith('--'))
const out = process.argv.find((a) => a.startsWith('--out='))?.slice(6)
// What shows once each kind of file has drawn, in the open tab.
const active = '.view[data-active="true"]'
const ready = {
  docx: `${active} .docx-page-content span`,
  xlsx: `${active} .sg-cells > *`,
  pptx: `${active} .sc-slide .slide-surface > *`,
  pdf: `${active} .page[data-loaded="true"] canvas.page-base`,
  md: `${active} .cm-content`,
}
const kinds = { docx: 'docx', docm: 'docx', dotx: 'docx', xlsx: 'xlsx', xlsm: 'xlsx', csv: 'xlsx', tsv: 'xlsx', pptx: 'pptx', pptm: 'pptx', potx: 'pptx', ppsx: 'pptx', pdf: 'pdf', md: 'md' }
const kind = kinds[file?.split('.').pop().toLowerCase()]
if (!kind) throw new Error(`Usage: profile.mjs <${Object.keys(kinds).join('|')} file>`)

const { browser, page, context } = await launch({ hosted: true, init: () => localStorage.setItem('workspace.engineTiming', '1') })
page.on('console', (m) => m.type() === 'info' && m.text().startsWith('[engine]') && console.log(m.text()))
try {
  await page.goto(process.env.WRITAN_URL ?? 'http://127.0.0.1:4173/', { waitUntil: 'domcontentloaded' })
  await page.waitForFunction(() => window.__workspace, null, { timeout: 15000 })
  if (process.argv.includes('--warm')) await page.waitForTimeout(3000)
  const cdp = await context.newCDPSession(page)
  await cdp.send('Profiler.enable')
  await cdp.send('Profiler.setSamplingInterval', { interval: 100 })
  await cdp.send('Profiler.start')
  const t0 = performance.now()
  const pageT0 = await page.evaluate(() => performance.now())
  await open(page, file)
  await page.waitForSelector(ready[kind], { timeout: 30000 })
  const ms = performance.now() - t0
  const { profile } = await cdp.send('Profiler.stop')
  // What loaded while the file opened, as a waterfall from the moment it was asked for.
  const loads = await page.evaluate(
    (t0) =>
      performance
        .getEntriesByType('resource')
        .filter((r) => r.startTime >= t0)
        .map((r) => `${(r.startTime - t0).toFixed(0).padStart(5)} → ${(r.responseEnd - t0).toFixed(0).padStart(5)} ms  ${r.name.split('/').pop().split('?')[0].slice(0, 60)}`),
    pageT0,
  )
  console.log(loads.join('\n'))
  if (out) writeFileSync(out, JSON.stringify(profile))
  const self = new Map()
  const byId = new Map(profile.nodes.map((n) => [n.id, n]))
  const dt = profile.timeDeltas
  profile.samples.forEach((id, i) => {
    const n = byId.get(id)
    const f = n.callFrame
    const key = `${f.functionName || '(anon)'} ${f.url.split('/').pop()}:${f.lineNumber + 1}`
    self.set(key, (self.get(key) ?? 0) + (dt[i] ?? 0) / 1000)
  })
  console.log(`open ${kind}: ${ms.toFixed(0)} ms`)
  for (const [k, v] of [...self].sort((a, b) => b[1] - a[1]).slice(0, 40)) console.log(v.toFixed(1).padStart(8), k)
} finally {
  await browser.close()
}
