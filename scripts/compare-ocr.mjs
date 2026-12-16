#!/usr/bin/env node
// Measures text recognition on the scans in tests/fixtures/ocr, so engines can be compared on
// the same pixels (docs/internals/pdf-and-ocr.md).
//
//   node scripts/compare-ocr.mjs --write   draws the scans again
//   node scripts/compare-ocr.mjs           reads them with Tesseract, as Linux and the web do
//
// Reading needs the app built with VITE_TEST_HOOKS=1 and the Hebrew and Arabic packs in
// .cache/tessdata (see tests/stress/ui/offline-ocr.mjs). Vision and Windows' OCR read the same
// scans in `cargo test --lib system_ocr::accuracy -- --nocapture` (desktop/services/src/system_ocr).

import { execFile } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { promisify } from 'node:util'
import { chromium } from 'playwright'

const run = promisify(execFile)

const root = path.resolve(import.meta.dirname, '..')
const dir = path.join(root, 'tests/fixtures/ocr')

const english = [
  'The quick brown fox jumps over the lazy dog.',
  'A bright morning filled the quiet valley.',
  'The river flows between the green hills.',
  'We walked across the bridge before lunch.',
]
const hebrew = [
  'שלום עולם זהו יום יפה ונעים',
  'השמש זורחת מעל ההרים הגבוהים',
  'אנחנו הולכים לאורך הנהר השקט',
  'בערב נחזור הביתה ונקרא ספר',
]
const arabic = [
  'هذا يوم جميل في فصل الربيع',
  'تشرق الشمس فوق الجبال العالية',
  'نسير على الطريق بجانب النهر',
  'وفي المساء نعود إلى البيت',
]
// A letter page at 200 dpi set in 11 point type: a heading and three paragraphs.
const page = [
  'Annual report of the town library',
  '',
  'The library lent more books this year than in any year since it',
  'opened. Children borrowed most of them, and the reading club that',
  'meets on Saturday mornings has grown to forty members. Two of the',
  'volunteers who started it still come every week.',
  '',
  'The roof over the reading room was repaired in the spring, after',
  'water came through during the March storms. The work cost less',
  'than the council had set aside, and the rest bought new shelves',
  'for the local history collection and a second scanner.',
  '',
  'Next year the library will stay open until eight on Thursdays.',
  'It will also lend laptops for a week at a time, and offer help',
  'with forms and letters on the first Monday of every month. We',
  'thank everyone who gave their time, books and money to us.',
]

const fixtures = [
  { name: 'Clean English', langs: ['eng'], lines: english },
  { name: 'Letter page', langs: ['eng'], lines: page, width: 1700, height: 2200, fontSize: 31, leading: 50, top: 220, font: 'Serif' },
  { name: 'Faint English', langs: ['eng'], lines: english, ink: 168, paper: 236, noise: 40 },
  { name: 'Low resolution English', langs: ['eng'], lines: english, fontSize: 42, shrink: 0.36 },
  { name: 'English rotated 90°', langs: ['eng'], lines: english, degrees: 90 },
  { name: 'English upside down', langs: ['eng'], lines: english, degrees: 180 },
  { name: 'English skewed -6°', langs: ['eng'], lines: english, degrees: -6 },
  { name: 'Clean Hebrew', langs: ['heb'], lines: hebrew, rtl: true },
  { name: 'Clean Arabic', langs: ['ara'], lines: arabic, font: 'Arabic', rtl: true, fontSize: 45, leading: 75 },
  {
    name: 'Mixed Hebrew and English', langs: ['heb', 'eng'], rtl: true,
    lines: [hebrew[0], 'A bright morning filled the quiet valley', hebrew[1], 'We walked across the bridge before lunch'],
  },
]

const fonts = {
  Sans: 'src/engine/fonts/LiberationSans-Regular.woff2',
  Serif: 'src/engine/fonts/LiberationSerif-Regular.woff2',
  Arabic: 'src/engine/fonts/pdf/NotoSansArabic-Regular.woff2',
}

const slug = (name) => name.toLowerCase().replace(/°/g, '').replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')

async function write() {
  const browser = await chromium.launch()
  try {
    const page = await browser.newPage()
    const faces = Object.entries(fonts).map(([family, file]) =>
      `@font-face { font-family: Fixture${family}; src: url(data:font/woff2;base64,${readFileSync(path.join(root, file)).toString('base64')}) format("woff2"); }`)
    await page.setContent(`<style>${faces.join('\n')}</style>`)
    mkdirSync(dir, { recursive: true })
    const manifest = []
    for (const fixture of fixtures) {
      const png = await page.evaluate(draw, fixture)
      const file = slug(fixture.name) + '.png'
      writeFileSync(path.join(dir, file), Buffer.from(png, 'base64'))
      manifest.push({ name: fixture.name, file, langs: fixture.langs, text: fixture.lines.filter(Boolean).join(' ') })
      console.log(file)
    }
    writeFileSync(path.join(dir, 'scans.json'), JSON.stringify(manifest, null, 2) + '\n')
  } finally {
    await browser.close()
  }
}

// Runs in Chromium.
async function draw({ lines, font = 'Sans', rtl = false, degrees = 0, fontSize = 42, leading = 69, width = 1080, height = 570, top, ink = 0, paper = 255, noise = 0, shrink = 1 }) {
  const spec = `${fontSize}px Fixture${font}`
  await document.fonts.load(spec, lines.join(' '))
  const quarter = Math.abs(degrees) === 90
  const canvas = document.createElement('canvas')
  canvas.width = quarter ? height : width
  canvas.height = quarter ? width : height
  const ctx = canvas.getContext('2d')
  ctx.fillStyle = `rgb(${paper},${paper},${paper})`
  ctx.fillRect(0, 0, canvas.width, canvas.height)
  ctx.translate(canvas.width / 2, canvas.height / 2)
  ctx.rotate(degrees * Math.PI / 180)
  ctx.translate(-width / 2, -height / 2)
  ctx.font = spec
  ctx.fillStyle = `rgb(${ink},${ink},${ink})`
  ctx.direction = rtl ? 'rtl' : 'ltr'
  ctx.textAlign = rtl ? 'right' : 'left'
  const first = top ?? (height - (lines.length - 1) * leading) / 2
  for (const [index, line] of lines.entries()) ctx.fillText(line, rtl ? width - 85 : 85, first + index * leading)
  ctx.setTransform(1, 0, 0, 1, 0, 0)
  if (noise) {
    // Specks of dust, the same ones every time.
    let seed = 1
    const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647
    const image = ctx.getImageData(0, 0, canvas.width, canvas.height)
    for (let i = 0; i < image.data.length; i += 4) {
      if (random() > 0.08) continue
      const value = Math.max(0, Math.min(255, image.data[i] + (random() < 0.5 ? -noise : noise)))
      image.data[i] = image.data[i + 1] = image.data[i + 2] = value
    }
    ctx.putImageData(image, 0, 0)
  }
  let out = canvas
  if (shrink !== 1) {
    out = document.createElement('canvas')
    out.width = Math.round(canvas.width * shrink)
    out.height = Math.round(canvas.height * shrink)
    const small = out.getContext('2d')
    small.imageSmoothingQuality = 'high'
    small.drawImage(canvas, 0, 0, out.width, out.height)
  }
  const blob = await new Promise((resolve) => out.toBlob(resolve, 'image/png'))
  const bytes = new Uint8Array(await blob.arrayBuffer())
  let binary = ''
  for (const byte of bytes) binary += String.fromCharCode(byte)
  return btoa(binary)
}

// Unicode NFC code points and whitespace-separated words, without bidi controls.
const normalize = (text) => text.normalize('NFC').replace(/\p{Bidi_Control}/gu, '').trim().replace(/\s+/gu, ' ')

function levenshtein(expected, actual) {
  let previous = Array.from({ length: actual.length + 1 }, (_, index) => index)
  for (const [row, token] of expected.entries()) {
    const current = [row + 1]
    for (const [column, candidate] of actual.entries()) {
      current.push(Math.min(current[column] + 1, previous[column + 1] + 1, previous[column] + Number(token !== candidate)))
    }
    previous = current
  }
  return previous[actual.length]
}

function errorRates(expected, actual) {
  const want = normalize(expected)
  const got = normalize(actual)
  const words = (text) => (text ? text.split(' ') : [])
  return {
    cer: levenshtein(Array.from(want), Array.from(got)) / Array.from(want).length,
    wer: levenshtein(words(want), words(got)) / words(want).length,
  }
}

/** The memory the test browser holds, in bytes: every process Playwright started. */
async function browserMemory() {
  if (process.platform === 'win32') {
    const { stdout } = await run('powershell', ['-NoProfile', '-Command',
      "(Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*ms-playwright*' } | Measure-Object WorkingSetSize -Sum).Sum"])
    return Number(stdout.trim()) || 0
  }
  const { stdout } = await run('ps', ['-axo', 'rss=,command='], { maxBuffer: 1 << 24 })
  return stdout.split('\n').filter((line) => line.includes('ms-playwright'))
    .reduce((sum, line) => sum + Number(line.trim().split(/\s+/)[0]) * 1024, 0)
}

/** Samples `browserMemory` until stopped; resolves to the most it saw. */
function samplePeak() {
  let peak = 0
  let running = true
  const done = (async () => {
    while (running) {
      peak = Math.max(peak, await browserMemory())
      await new Promise((resolve) => setTimeout(resolve, 50))
    }
    return Math.max(peak, await browserMemory())
  })()
  return () => {
    running = false
    return done
  }
}

async function read() {
  const { downloadPacks, requirePacks, withOcrBrowser } = await import('../tests/stress/ui/offline-ocr.mjs')
  // --langs=eng,ara keeps only the scans in those languages, to match what a system reads.
  const only = process.argv.find((arg) => arg.startsWith('--langs='))?.slice(8).split(',')
  const scans = JSON.parse(readFileSync(path.join(dir, 'scans.json'), 'utf8'))
    .filter((scan) => !only || scan.langs.every((code) => only.includes(code)))
  const langs = [...new Set(scans.flatMap((scan) => scan.langs))].filter((code) => code !== 'eng')
  requirePacks(langs)
  await withOcrBrowser(async ({ page }) => {
    await downloadPacks(page, langs)
    const images = scans.map((scan) => readFileSync(path.join(dir, scan.file)).toString('base64'))
    await page.evaluate(async (images) => {
      const pixels = async (base64) => {
        const bytes = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0))
        const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }))
        const canvas = new OffscreenCanvas(bitmap.width, bitmap.height)
        const ctx = canvas.getContext('2d')
        ctx.drawImage(bitmap, 0, 0)
        return ctx.getImageData(0, 0, bitmap.width, bitmap.height)
      }
      window.ocrPixels = await Promise.all(images.map(pixels))
    }, images)
    // Settle, then measure what reading adds: the engine, its data and its work.
    await new Promise((resolve) => setTimeout(resolve, 1000))
    const before = await browserMemory()
    const stop = samplePeak()
    const results = await page.evaluate(async (scans) => {
      const client = new window.ocrApi.ocrClient.OcrClient()
      const out = []
      try {
        // The first page also starts the engine; it isn't timed.
        const warm = window.ocrPixels[0]
        await client.recognize({ data: warm.data, width: warm.width, height: warm.height }, { langs: scans[0].langs })
        for (const [index, scan] of scans.entries()) {
          const { data, width, height } = window.ocrPixels[index]
          const times = []
          let text = ''
          for (let run = 0; run < 3; run++) {
            const result = await client.recognize({ data, width, height }, { langs: scan.langs })
            times.push(result.elapsedMs)
            text = result.text
          }
          times.sort((a, b) => a - b)
          out.push({ text, ms: times[1] })
        }
      } finally {
        client.dispose()
      }
      return out
    }, scans)
    const peak = await stop()
    console.log('| Scan | CER | WER | ms per page |')
    console.log('| --- | ---: | ---: | ---: |')
    for (const [index, scan] of scans.entries()) {
      const { cer, wer } = errorRates(scan.text, results[index].text)
      console.log(`| ${scan.name} | ${(100 * cer).toFixed(1)}% | ${(100 * wer).toFixed(1)}% | ${Math.round(results[index].ms)} |`)
    }
    console.log(`Peak memory added: ${Math.round((peak - before) / 1e6)} MB`)
  })
}

await (process.argv.includes('--write') ? write() : read())
