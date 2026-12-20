// How Word pages measure fonts (src/engine/host.ts, src/engine/paint.ts): the line-height probe
// sits in a contained box and measures what a span on the page would; each size keeps its own
// whole-pixel metrics; opening another document with loaded fonts measures nothing again; and a
// face that loads late is measured again before the page's style rules are emptied.
// node tests/stress/ui/font-metrics.mjs (ENGINE=webkit for WebKit)
import { copyFileSync, mkdirSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { check, done, launch, open, start, TMP } from './harness.mjs'

const samples = resolve(import.meta.dirname, '../samples')
const dir = join(TMP, 'font-metrics')
mkdirSync(dir, { recursive: true })
const first = join(dir, 'first.docx')
const second = join(dir, 'second.docx')
copyFileSync(join(samples, 'L1-layout-check.docx'), first)
copyFileSync(join(samples, 'L1-layout-check.docx'), second)

// Counts the probe's layout reads, and the reads made while a page's style rules are emptied.
function init() {
  const stats = (window.__fontProbe = { reads: 0, readsWhileCleared: 0, clears: 0 })
  let cleared = 0
  // host.ts measures line heights with a span of "Hg" at the normal line height.
  const isProbe = (el) => el.tagName === 'SPAN' && el.textContent === 'Hg' && el.style.lineHeight === 'normal'
  const rect = Element.prototype.getBoundingClientRect
  Element.prototype.getBoundingClientRect = function () {
    if (isProbe(this)) {
      stats.reads++
      if (cleared) stats.readsWhileCleared++
    }
    return rect.call(this)
  }
  const text = Object.getOwnPropertyDescriptor(Node.prototype, 'textContent')
  Object.defineProperty(HTMLStyleElement.prototype, 'textContent', {
    get() {
      return text.get.call(this)
    },
    set(value) {
      if (value === '' && (text.get.call(this) || this.sheet?.cssRules.length)) {
        cleared++
        stats.clears++
      }
      text.set.call(this, value)
    },
  })
  const insert = CSSStyleSheet.prototype.insertRule
  CSSStyleSheet.prototype.insertRule = function (...args) {
    cleared = 0
    return insert.apply(this, args)
  }
}

const { browser, page, logs } = await launch({ init })
const ready = '.view[data-active="true"] .docx-page-content span'
const stats = () => page.evaluate(() => ({ ...window.__fontProbe }))
// Faces that load late reach the editors 30 ms after they arrive (host.ts), and each measures
// again: wait until no font has been measured for 300 ms.
const settled = () =>
  page.evaluate(async () => {
    await document.fonts.ready
    const until = performance.now() + 5000
    let reads
    do {
      reads = window.__fontProbe.reads
      await new Promise((r) => setTimeout(r, 300))
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    } while (reads !== window.__fontProbe.reads && performance.now() < until)
  })
try {
  await start(page)
  await open(page, first)
  await page.waitForSelector(ready, { timeout: 30000 })
  await settled()

  const probe = await page.evaluate(() => {
    const box = document.querySelector('[data-font-probe]')
    const span = box?.firstElementChild
    if (!box || !span) return null
    const loose = document.createElement('span')
    loose.style.cssText = 'position:absolute;visibility:hidden;left:-9999px;top:0;line-height:normal;white-space:pre'
    loose.textContent = 'Hg'
    document.body.append(loose)
    const mismatches = []
    for (const family of ['Carlito', 'Caladea', 'Liberation Sans', 'Liberation Serif', 'Liberation Mono']) {
      for (const size of [8, 10, 12, 14.67, 24, 48, 72]) {
        const font = `${size}px "${family}"`
        loose.style.font = span.style.font = font
        loose.style.lineHeight = span.style.lineHeight = 'normal'
        const a = span.getBoundingClientRect().height
        const b = loose.getBoundingClientRect().height
        if (!(a > 0) || a !== b) mismatches.push(`${font}: ${a} vs ${b}`)
      }
    }
    loose.remove()
    return { contain: getComputedStyle(box).contain, parent: box.parentElement === document.body, mismatches }
  })
  check('the line-height probe sits in a strictly contained box', probe?.parent && /strict|size layout (style )?paint/.test(probe.contain), JSON.stringify(probe))
  check('the contained probe measures what a span on the page does', probe?.mismatches.length === 0, probe?.mismatches.slice(0, 5).join('; '))

  // Each style's line box is the canvas ascent plus descent at its own size: browsers round
  // those to whole pixels per size, so they aren't scaled from one size.
  const rules = await page.evaluate(() => {
    const prefix = window.__docxEditor.styles.prefix
    const ctx = new OffscreenCanvas(1, 1).getContext('2d')
    const out = []
    for (const sheet of document.styleSheets) {
      let list
      try {
        list = [...sheet.cssRules]
      } catch {
        continue
      }
      for (const rule of list) {
        if (!rule.selectorText?.startsWith(`.${prefix}`)) continue
        ctx.font = rule.style.font
        const m = ctx.measureText('Hg')
        out.push({ font: rule.style.font, height: parseFloat(rule.style.height), expected: +(m.fontBoundingBoxAscent + m.fontBoundingBoxDescent).toFixed(2) })
      }
    }
    return out
  })
  const sizes = new Set(rules.map((r) => /(\d+(?:\.\d+)?)px/.exec(r.font)?.[1]))
  const off = rules.filter((r) => Math.abs(r.height - r.expected) > 0.005)
  check('the document has styles at several sizes', sizes.size >= 2, [...sizes].join(', '))
  check('every style keeps the metrics of its own size', rules.length > 0 && off.length === 0, JSON.stringify(off.slice(0, 3)))

  // Another document in the same, loaded fonts measures nothing again.
  const before = await stats()
  await open(page, second)
  await page.waitForFunction((n) => window.__workspace.useWorkspace.getState().tabs.length === n, 2)
  await page.waitForSelector(ready, { timeout: 30000 })
  await settled()
  const after = await stats()
  check('opening a second document in loaded fonts measures no font again', after.reads === before.reads, `${after.reads - before.reads} probe reads`)

  // A face that loads late (italic) measures every style again, keeping their ids, and reads
  // every metric before the page's style rules are emptied.
  const styled = await page.evaluate(async () => {
    const e = window.__docxEditor
    const ids = () => [...e.styles['sheet'].sheet.cssRules].map((r) => r.selectorText)
    const italics = () => [...document.fonts].filter((face) => face.style === 'italic' && face.status === 'loaded').length
    const italicsBefore = italics()
    const remeasure = e.styles.remeasure.bind(e.styles)
    let calls = 0
    let kept = true
    e.styles.remeasure = () => {
      calls++
      const was = ids()
      remeasure()
      const now = ids()
      kept &&= was.every((id, i) => now[i] === id)
    }
    const start = { ...window.__fontProbe }
    e.run({ cmd: 'toggle', what: 'italic' })
    e.run({ cmd: 'insertText', text: 'Italic' })
    const until = performance.now() + 5000
    while (!calls && performance.now() < until) await new Promise((r) => setTimeout(r, 50))
    await new Promise((r) => setTimeout(r, 100))
    return { italicsLoaded: italics() - italicsBefore, calls, kept, readsWhileCleared: window.__fontProbe.readsWhileCleared - start.readsWhileCleared, clears: window.__fontProbe.clears - start.clears }
  })
  check('the italic face loads late, after the document opened', styled.italicsLoaded > 0, JSON.stringify(styled))
  check('a face loading late measures the styles again', styled.calls >= 1 && styled.clears >= 1, JSON.stringify(styled))
  check('measuring again keeps every style id', styled.kept, JSON.stringify(styled))
  check('no font is measured while the page has no style rules', styled.readsWhileCleared === 0, JSON.stringify(styled))
} finally {
  await done(browser, logs)
}
