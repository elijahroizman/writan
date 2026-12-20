// Pictures in every format Writan knows. Each opens in the Images viewer and shows its pixels:
// natively (GIF, BMP, icon, AVIF, SVG) or through Writan's own readers (TIFF, HEIC, EMF, WMF).
// A Word document shows its EMF, WMF, TIFF and HEIC pictures, exports them to PDF, and takes a
// HEIC pasted into it as a JPEG. The color pictures are 48 × 32, red on the left and blue on the right.
// Two odd-width TIFF scans check that Word saves grayscale PNGs at their original bit depth.
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { crc32, deflateSync, inflateSync } from 'node:zlib'
import JSZip from 'jszip'
import { launch, start, check, done, shot, open, TMP } from './harness.mjs'

const dir = join(TMP, 'image-formats')
mkdirSync(dir, { recursive: true })
const W = 48
const H = 32
const RED = [220, 40, 40]
const BLUE = [40, 120, 220]
const colorAt = (x) => (x < W / 2 ? RED : BLUE)

// Made with Pillow (HEIC and AVIF can't be made in a browser, and GIF needs LZW).
const HEIC = Buffer.from(
  'AAAAHGZ0eXBoZWljAAAAAG1pZjFoZWljbWlhZgAAAX1tZXRhAAAAAAAAACFoZGxyAAAAAAAAAABwaWN0AAAAAAAAAAAAAAAAAAAA' +
  'ACJpbG9jAAAAAERAAAEAAQAAAAABoQABAAAAAAAAAJYAAAAjaWluZgAAAAAAAQAAABVpbmZlAgAAAAABAABodmMxAAAAAA5waXRt' +
  'AAAAAAABAAAA/WlwcnAAAADdaXBjbwAAAHZodmNDAQNwAAAAkAAAAAAAHvAA/P34+AAADwNgAAEAGEABDAH//wNwAAADAJAAAAMA' +
  'AAMAHroCQGEAAQAqQgEBA3AAAAMAkAAAAwAAAwAeoCCBBZbq5Ka5uAhoMCAAAAMDIAAAAwAhYgABAAZEAcFzwIkAAAATY29scm5j' +
  'bHgAAQANAAaAAAAAFGlzcGUAAAAAAAAAQAAAAEAAAAAoY2xhcAAAADAAAAABAAAAIAAAAAH////wAAAAAv///+AAAAACAAAAEHBp' +
  'eGkAAAAAAwgICAAAABhpcG1hAAAAAAAAAAEAAQWBAgMFhAAAAJ5tZGF0AAAAkigBrwY4Wve237F7///WUfof09ZAh8Eib3i3vvxA' +
  'O//0cxudFhQI9AaVDO1D1HXxnNd/SJGxEYY/n/F/F7Fm4mMMUHm7UUgMjJpj8MIpPKNCOYtwpC5ZiClvV6LOO4Hd4xVXyX/U6T45' +
  '6kdMNYl63nc69h9GSTJ+bRTecLrYet/H+OfP6E+aBeIz0G6x608Bqtfc',
  'base64',
)
const AVIF = Buffer.from(
  'AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAADrbWV0YQAAAAAAAAAhaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAA' +
  'AAAAAAAOcGl0bQAAAAAAAQAAAB5pbG9jAAAAAEQAAAEAAQAAAAEAAAETAAAALQAAAChpaW5mAAAAAAABAAAAGmluZmUCAAAAAAEA' +
  'AGF2MDFDb2xvcgAAAABqaXBycAAAAEtpcGNvAAAAFGlzcGUAAAAAAAAAMAAAACAAAAAQcGl4aQAAAAADCAgIAAAADGF2MUOBAAwA' +
  'AAAAE2NvbHJuY2x4AAEADQAGgAAAABdpcG1hAAAAAAAAAAEAAQQBAoMEAAAANW1kYXQSAAoJGBUv+0QENBoQMh5Egf39qkAggg+Q' +
  'AADcq68mKtS4rFshDyFxRujXjgo=',
  'base64',
)
// Red on the left, see-through on the right.
const SEE_THROUGH_WEBP = Buffer.from('UklGRigAAABXRUJQVlA4TBsAAAAvL8AHEA8wKMM9KPMf8BALJvOXzqA7ov9R4RwA', 'base64')
const GIF = Buffer.from(
  'R0lGODdhMAAgAIEAANwoKCh43AAAAAAAACwAAAAAMAAgAEAIfgABCBxIsKDBgQESKlzIsKHCgxAjOpxIMaLFghQzMrzIEYDGjwE6' +
  'XgSpUaRFkhlNSkQ5USVEli1dGoTpUOZMmhttEsSZU6dAngt9IgSaUOhPoiGNIk0qdKlRj0ifOlUalSpRqVWbZvU5VetVq0CxfvUa' +
  'FixPsWXJnjWLEy3PgAA7',
  'base64',
)

function png() {
  const raw = Buffer.alloc((W * 3 + 1) * H)
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) Buffer.from(colorAt(x)).copy(raw, y * (W * 3 + 1) + 1 + x * 3)
  const chunk = (type, data) => {
    const out = Buffer.alloc(12 + data.length)
    out.writeUInt32BE(data.length, 0)
    out.write(type, 4, 'ascii')
    data.copy(out, 8)
    out.writeUInt32BE(crc32(Buffer.concat([Buffer.from(type, 'ascii'), data])), 8 + data.length)
    return out
  }
  const ihdr = Buffer.alloc(13)
  ihdr.writeUInt32BE(W, 0)
  ihdr.writeUInt32BE(H, 4)
  ihdr.set([8, 2, 0, 0, 0], 8)
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))])
}

function bmp() {
  const row = Math.ceil((W * 3) / 4) * 4
  const out = Buffer.alloc(54 + row * H)
  out.write('BM', 0, 'ascii')
  out.writeUInt32LE(out.length, 2)
  out.writeUInt32LE(54, 10)
  out.writeUInt32LE(40, 14)
  out.writeInt32LE(W, 18)
  out.writeInt32LE(H, 22)
  out.writeUInt16LE(1, 26)
  out.writeUInt16LE(24, 28)
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) Buffer.from([...colorAt(x)].reverse()).copy(out, 54 + (H - 1 - y) * row + x * 3)
  return out
}

/** One strip of RGB or WhiteIsZero grayscale pixels, optionally compressed or rotated. */
function tiff({ grayBits = 0, compressed = false, orientation = 1 } = {}) {
  const width = grayBits ? W - 1 : W
  const samples = grayBits ? 1 : 3
  const stride = Math.ceil(width * (grayBits || 24) / 8)
  const pixels = Buffer.alloc(stride * H)
  for (let y = 0; y < H; y++) {
    const start = y * stride
    if (grayBits) {
      // WhiteIsZero. The first 24 pixels are black or dark gray.
      pixels.fill(grayBits === 1 ? 255 : 192, start, start + (24 * grayBits) / 8)
    } else {
      for (let x = 0; x < W; x++) Buffer.from(colorAt(x)).copy(pixels, start + x * 3)
    }
  }
  const strip = compressed ? deflateSync(pixels) : pixels
  const entries = [
    [256, 3, 1, width], [257, 3, 1, H], [258, 3, samples, grayBits || 134], [259, 3, 1, compressed ? 8 : 1], [262, 3, 1, grayBits ? 0 : 2],
    [273, 4, 1, 140], [274, 3, 1, orientation], [277, 3, 1, samples], [278, 3, 1, H], [279, 4, 1, strip.length],
  ]
  const out = Buffer.alloc(140 + strip.length)
  out.write('II', 0, 'ascii')
  out.writeUInt16LE(42, 2)
  out.writeUInt32LE(8, 4)
  out.writeUInt16LE(entries.length, 8)
  entries.forEach(([tag, type, count, value], i) => {
    const at = 10 + i * 12
    out.writeUInt16LE(tag, at)
    out.writeUInt16LE(type, at + 2)
    out.writeUInt32LE(count, at + 4)
    if (type === 3 && count === 1) out.writeUInt16LE(value, at + 8)
    else out.writeUInt32LE(value, at + 8)
  })
  for (let i = 0; i < 3; i++) out.writeUInt16LE(8, 134 + i * 2)
  strip.copy(out, 140)
  return out
}

/** An icon holding the PNG. */
function ico() {
  const image = png()
  const head = Buffer.alloc(22)
  head.writeUInt16LE(1, 2)
  head.writeUInt16LE(1, 4)
  head.set([W, H, 0, 0], 6)
  head.writeUInt16LE(1, 10)
  head.writeUInt16LE(32, 12)
  head.writeUInt32LE(image.length, 14)
  head.writeUInt32LE(22, 18)
  return Buffer.concat([head, image])
}

const colorref = ([r, g, b]) => r | (g << 8) | (b << 16)

/** An EMF that fills the two halves with no outline. */
function emf() {
  const record = (type, ...ints) => {
    const out = Buffer.alloc(8 + ints.length * 4)
    out.writeUInt32LE(type, 0)
    out.writeUInt32LE(out.length, 4)
    ints.forEach((v, i) => out.writeInt32LE(v | 0, 8 + i * 4))
    return out
  }
  const NULL_PEN = 0x80000008 | 0
  const body = [
    record(37, NULL_PEN),
    record(39, 1, 0, colorref(RED), 0),
    record(37, 1),
    record(43, 0, 0, W / 2, H),
    record(39, 2, 0, colorref(BLUE), 0),
    record(37, 2),
    record(43, W / 2, 0, W, H),
    record(14, 0, 16, 20),
  ]
  const header = Buffer.alloc(88)
  header.writeUInt32LE(1, 0)
  header.writeUInt32LE(88, 4)
  ;[0, 0, W - 1, H - 1].forEach((v, i) => header.writeInt32LE(v, 8 + i * 4))
  // The frame in hundredths of a millimetre, on a 96-dpi reference device (1024 px is 270.93 mm).
  ;[0, 0, Math.round((W * 2540) / 96), Math.round((H * 2540) / 96)].forEach((v, i) => header.writeInt32LE(v, 24 + i * 4))
  header.writeUInt32LE(0x464d4520, 40)
  header.writeUInt32LE(0x10000, 44)
  header.writeUInt32LE(88 + body.reduce((n, b) => n + b.length, 0), 48)
  header.writeUInt32LE(body.length + 1, 52)
  header.writeUInt16LE(3, 56)
  header.writeInt32LE(1024, 72)
  header.writeInt32LE(768, 76)
  header.writeInt32LE(271, 80)
  header.writeInt32LE(203, 84)
  return Buffer.concat([header, ...body])
}

/** A placeable WMF that does the same as emf(). */
function wmf() {
  const record = (fn, ...words) => {
    const out = Buffer.alloc(6 + words.length * 2)
    out.writeUInt32LE(3 + words.length, 0)
    out.writeUInt16LE(fn, 4)
    words.forEach((v, i) => out.writeUInt16LE(v & 0xffff, 6 + i * 2))
    return out
  }
  const brush = (rgb) => record(0x02fc, 0, colorref(rgb) & 0xffff, colorref(rgb) >>> 16, 0)
  const records = [
    record(0x020b, 0, 0),
    record(0x020c, H, W),
    record(0x02fa, 5, 0, 0, 0, 0),
    record(0x012d, 0),
    brush(RED),
    record(0x012d, 1),
    record(0x041b, H, W / 2, 0, 0),
    record(0x01f0, 1),
    brush(BLUE),
    record(0x012d, 1),
    record(0x041b, H, W, 0, W / 2),
    record(0x0000),
  ]
  const words = 9 + records.reduce((n, r) => n + r.length / 2, 0)
  const header = Buffer.alloc(18)
  header.writeUInt16LE(1, 0)
  header.writeUInt16LE(9, 2)
  header.writeUInt16LE(0x300, 4)
  header.writeUInt32LE(words, 6)
  header.writeUInt16LE(2, 10)
  header.writeUInt32LE(Math.max(...records.map((r) => r.length / 2)), 12)
  const placeable = Buffer.alloc(22)
  placeable.writeUInt32LE(0x9ac6cdd7, 0)
  placeable.writeInt16LE(0, 6)
  placeable.writeInt16LE(0, 8)
  placeable.writeInt16LE(W, 10)
  placeable.writeInt16LE(H, 12)
  placeable.writeUInt16LE(96, 14)
  let sum = 0
  for (let i = 0; i < 20; i += 2) sum ^= placeable.readUInt16LE(i)
  placeable.writeUInt16LE(sum, 20)
  return Buffer.concat([placeable, header, ...records])
}

const svg = Buffer.from(
  `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}"><rect width="${W / 2}" height="${H}" fill="rgb(${RED})"/><rect x="${W / 2}" width="${W / 2}" height="${H}" fill="rgb(${BLUE})"/></svg>`,
)

const files = {
  'gif.gif': GIF,
  'bmp.bmp': bmp(),
  'icon.ico': ico(),
  'tiff.tif': tiff(),
  'avif.avif': AVIF,
  'heic.heic': HEIC,
  'svg.svg': svg,
  // Too far in for the first bytes to say it's an SVG: the name has to.
  'comment.svg': Buffer.concat([Buffer.from(`<!-- ${'x'.repeat(2000)} -->\n`), svg]),
  'emf.emf': emf(),
  'wmf.wmf': wmf(),
  'see-through.webp': SEE_THROUGH_WEBP,
  'png.png': png(),
}
const paths = {}
for (const [name, bytes] of Object.entries(files)) writeFileSync((paths[name] = join(dir, name)), bytes)

/** A Word document with each picture in its own paragraph, as Word saves pictures. */
async function wordWith(pictures) {
  const zip = new JSZip()
  const types = { emf: 'image/x-emf', wmf: 'image/x-wmf', tif: 'image/tiff', heic: 'image/heic' }
  zip.file(
    '[Content_Types].xml',
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>${Object.entries(types).map(([e, t]) => `<Default Extension="${e}" ContentType="${t}"/>`).join('')}<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>`,
  )
  zip.file('_rels/.rels', `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`)
  const emu = 9525 * 4
  let body = ''
  let rels = ''
  pictures.forEach((name, i) => {
    const id = `rId${i + 1}`
    zip.file(`word/media/${name}`, files[name])
    rels += `<Relationship Id="${id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/${name}"/>`
    body += `<w:p><w:r><w:t>${name}</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="${W * emu}" cy="${H * emu}"/><wp:docPr id="${i + 1}" name="${name}"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="${i + 1}" name="${name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="${id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="${W * emu}" cy="${H * emu}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>`
  })
  zip.file('word/_rels/document.xml.rels', `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${rels}</Relationships>`)
  zip.file(
    'word/document.xml',
    `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><w:body>${body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>`,
  )
  return zip.generateAsync({ type: 'nodebuffer' })
}

/** The colour at (fx, fy), fractions of the way across and down, of a canvas or an image in the page. */
const colorOf = (page, selector, fx, fy) =>
  page.evaluate(
    ([selector, fx, fy]) => {
      const el = document.querySelector(selector)
      if (!el) return null
      const w = el.naturalWidth ?? el.width
      const h = el.naturalHeight ?? el.height
      const c = document.createElement('canvas')
      c.width = w
      c.height = h
      const ctx = c.getContext('2d')
      ctx.drawImage(el, 0, 0)
      return [...ctx.getImageData(Math.floor(w * fx), Math.floor(h * fy), 1, 1).data.slice(0, 3)]
    },
    [selector, fx, fy],
  )
const near = (got, want) => !!got && got.every((v, i) => Math.abs(v - want[i]) <= 40)

const { browser, page, logs } = await launch({ viewport: { width: 1200, height: 1000 } })
try {
  await start(page)

  // ── The Images viewer
  const expected = {
    'gif.gif': ['GIF', 'Convert to JPG'],
    'bmp.bmp': ['BMP', 'Convert to JPG'],
    'icon.ico': ['ICO', 'Convert to JPG'],
    'tiff.tif': ['TIFF', 'Convert to JPG'],
    'avif.avif': ['AVIF', 'Convert to JPG'],
    'heic.heic': ['HEIC', 'Convert to JPG'],
    'svg.svg': ['SVG', 'Convert to JPG'],
    'comment.svg': ['SVG', 'Convert to JPG'],
    'emf.emf': ['EMF', 'Convert to PNG'],
    'wmf.wmf': ['WMF', 'Convert to JPG'],
  }
  for (const [name, [label, edit]] of Object.entries(expected)) {
    await open(page, paths[name])
    const view = '.view[data-active="true"]'
    const canvas = `${view} .img-picture`
    const shown = await page
      .waitForSelector(`${canvas}, ${view} .img-error`, { timeout: 20000 })
      .then((el) => el.evaluate((n) => (n.classList.contains('img-error') ? n.textContent : 'ok')))
      .catch((err) => String(err))
    check(`${name} opens in the Images viewer`, shown === 'ok', shown)
    if (shown !== 'ok') continue
    const status = await page.locator(`${view} .img-status`).textContent()
    check(`${name}: the status names its format`, status.includes(`· ${label} ·`), status)
    check(`${name}: left half is red`, near(await colorOf(page, canvas, 0.2, 0.5), RED), JSON.stringify(await colorOf(page, canvas, 0.2, 0.5)))
    check(`${name}: right half is blue`, near(await colorOf(page, canvas, 0.8, 0.5), BLUE), JSON.stringify(await colorOf(page, canvas, 0.8, 0.5)))
    // Labelled once the picture has been checked for see-through parts.
    const button = await page
      .waitForFunction(([sel, want]) => document.querySelector(sel)?.textContent === want, [`${view} .img-text-btn`, edit], { timeout: 5000 })
      .then(() => edit)
      .catch(() => page.locator(`${view} .img-text-btn`).textContent().catch(() => null))
    check(`${name}: opens for viewing, with "${edit}"`, button === edit, String(button))
    if (name === 'emf.emf') await shot(page, join(dir, 'viewer-emf.png'), `${view} .img-viewer`)
  }
  const drawn = await page.evaluate(() => {
    const s = window.__workspace.useWorkspace.getState()
    return s.tabs.filter((t) => t.kind === 'image').length
  })
  check('every picture opened as an image tab', drawn === Object.keys(expected).length, String(drawn))

  // ── A picture with see-through parts converts to PNG, as JPG has none. It's checked once the picture is shown.
  const view = '.view[data-active="true"]'
  await open(page, paths['see-through.webp'])
  await page.waitForSelector(`${view} .img-picture`, { timeout: 20000 })
  const seeThrough = await page
    .waitForFunction((sel) => document.querySelector(sel)?.textContent === 'Convert to PNG', `${view} .img-text-btn`, { timeout: 5000 })
    .then(() => 'Convert to PNG')
    .catch(() => page.locator(`${view} .img-text-btn`).textContent())
  check('a see-through WebP opens with "Convert to PNG"', seeThrough === 'Convert to PNG', String(seeThrough))
  const tabCount = await page.evaluate(() => window.__workspace.useWorkspace.getState().tabs.length)
  await page.locator(`${view} .img-text-btn`).click()
  await page.waitForFunction((n) => window.__workspace.useWorkspace.getState().tabs.length > n, tabCount, { timeout: 10000 })
  const copy = await page.evaluate(async () => {
    const tab = window.__workspace.useWorkspace.getState().tabs.at(-1)
    const bytes = tab.bytes ?? (await window.__workspace.getEditor(tab.id)?.getBytes())
    return { name: tab.title, path: tab.path, png: !!bytes && bytes[0] === 0x89 && bytes[1] === 0x50 }
  })
  check('Convert to PNG opens an unsaved PNG copy', !copy.path?.includes('see-through.webp') && copy.png, JSON.stringify(copy))

  // ── A mark drawn on a PNG, undone and done again: undo shows the picture as it was underneath
  await open(page, paths['png.png'])
  const picture = `${view} .img-picture`
  await page.waitForSelector(picture, { timeout: 20000 })
  await page.locator(`${view} button[aria-label^="Draw"]`).click()
  const box = await page.locator(picture).boundingBox()
  await page.mouse.move(box.x + box.width * 0.55, box.y + box.height * 0.5)
  await page.mouse.down()
  await page.mouse.move(box.x + box.width * 0.75, box.y + box.height * 0.5, { steps: 4 })
  await page.mouse.move(box.x + box.width * 0.95, box.y + box.height * 0.5, { steps: 4 })
  await page.mouse.up()
  const marked = await colorOf(page, picture, 0.75, 0.5)
  await page.locator(`${view} button[aria-label^="Undo"]`).click()
  const undone = await colorOf(page, picture, 0.75, 0.5)
  await page.locator(`${view} button[aria-label^="Redo"]`).click()
  const redone = await colorOf(page, picture, 0.75, 0.5)
  check('a pen mark shows on the picture', !near(marked, BLUE), JSON.stringify(marked))
  check('undo takes it off again, leaving the picture as it was', near(undone, BLUE), JSON.stringify(undone))
  check('redo puts it back', !near(redone, BLUE), JSON.stringify(redone))
  await page.locator(`${view} button[aria-label^="Undo"]`).click()
  const undoneAgain = await colorOf(page, picture, 0.75, 0.5)
  check('undo after redo takes it off again', near(undoneAgain, BLUE), JSON.stringify(undoneAgain))

  // ── A file Writan doesn't open says so, without listing what it does
  const other = join(dir, 'notes.xyz')
  writeFileSync(other, 'hello')
  await open(page, other)
  const refused = await page.locator('[role=alertdialog], [role=dialog]').first().textContent({ timeout: 5000 }).catch(() => '')
  check('a file Writan doesn’t open says just that', refused.includes('“notes.xyz” isn\'t a file type Writan opens.') && !refused.includes('PowerPoint'), refused)
  await page.keyboard.press('Escape')
  await page.locator('[role=alertdialog], [role=dialog]').first().waitFor({ state: 'detached', timeout: 5000 }).catch(() => {})

  // ── A Word document with EMF, WMF, TIFF and HEIC pictures
  const docx = join(dir, 'pictures.docx')
  const inDoc = ['emf.emf', 'wmf.wmf', 'tiff.tif', 'heic.heic']
  writeFileSync(docx, await wordWith(inDoc))
  await open(page, docx)
  const images = '.view[data-active="true"] .docx-page-content .im img'
  const loaded = await page
    .waitForFunction((sel) => [...document.querySelectorAll(sel)].filter((i) => i.complete && i.naturalWidth > 0).length === 4, images, { timeout: 30000 })
    .then(() => true)
    .catch(() => false)
  check('Word shows all four pictures', loaded, `${await page.locator(images).count()} img, ${await page.locator('.view[data-active="true"] .im.missing').count()} missing`)
  for (const [i, name] of inDoc.entries()) {
    const colors = await page
      .evaluate(
        ([sel, i]) => {
          const img = document.querySelectorAll(sel)[i]
          const c = document.createElement('canvas')
          c.width = img.naturalWidth
          c.height = img.naturalHeight
          const ctx = c.getContext('2d')
          ctx.drawImage(img, 0, 0)
          const at = (fx) => [...ctx.getImageData(Math.floor(c.width * fx), Math.floor(c.height / 2), 1, 1).data.slice(0, 3)]
          return [at(0.2), at(0.8)]
        },
        [images, i],
      )
      .catch(() => null)
    check(`Word draws the ${name} picture`, !!colors && near(colors[0], RED) && near(colors[1], BLUE), JSON.stringify(colors))
  }
  await shot(page, join(dir, 'word.png'), '.view[data-active="true"] .docx-page')

  // ── Exported to PDF, every picture is in it: the TIFF and HEIC as pictures, the metafiles as vector shapes
  const pdf = Buffer.from(
    await page.evaluate(async (path) => {
      const api = await window.__loadPdfOcrTestApi()
      const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === path)
      return [...(await api.exporter.exportWordToPdf(await window.__workspace.getEditor(tab.id).getBytes()))]
    }, docx),
  )
  const pictures = (pdf.toString('latin1').match(/\/Subtype\s*\/Image\b/g) ?? []).length
  check('the PDF has the TIFF and HEIC pictures', pictures === 2, `${pictures} images`)
  let content = ''
  for (const m of pdf.toString('latin1').matchAll(/stream\r?\n/g)) {
    const end = pdf.indexOf('endstream', m.index + m[0].length)
    try {
      content += inflateSync(pdf.subarray(m.index + m[0].length, end)).toString('latin1')
    } catch {
      // Not a deflated stream.
    }
  }
  const fills = [...content.matchAll(/([\d.]+) ([\d.]+) ([\d.]+) rg/g)].map((m) => m.slice(1, 4).map((v) => Math.round(Number(v) * 255)))
  const reds = fills.filter((c) => near(c, RED) && c[0] > 200).length
  const blues = fills.filter((c) => near(c, BLUE) && c[2] > 200).length
  check('the PDF draws the EMF and WMF as vector shapes', reds === 2 && blues === 2, `${reds} red, ${blues} blue fills`)

  const exportTiff = async (bytes) => Buffer.from(await page.evaluate(async (data) => {
    const { exporter } = await window.__loadPdfOcrTestApi()
    return [...await exporter.exportImageToPdf(Uint8Array.from(data), 'scan.tif')]
  }, [...bytes]))
  const upright = tiff({ compressed: true })
  const strip = upright.subarray(140)
  check('PDF keeps the original compressed TIFF strip', (await exportTiff(upright)).includes(strip))
  const rotated = await exportTiff(tiff({ compressed: true, orientation: 6 }))
  check('PDF decodes rotated TIFFs before embedding', !rotated.includes(strip)
    && rotated.includes(`/Width ${H}\n`) && rotated.includes(`/Height ${W}\n`))

  // ── A HEIC pasted into Word goes in as a JPEG
  const before = await page.evaluate(async (path) => {
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === path)
    return (await window.__workspace.getEditor(tab.id).getBytes()).length
  }, docx)
  const paste = (buffer, name, type) => page.evaluate(([b64, name, type]) => {
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))
    const data = new DataTransfer()
    data.items.add(new File([bytes], name, { type }))
    const input = document.querySelector('.view[data-active="true"] textarea.wp-input')
    input.focus()
    input.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }))
  }, [buffer.toString('base64'), name, type])
  await paste(HEIC, 'photo.heic', 'image/heic')
  await page.waitForFunction((sel) => [...document.querySelectorAll(sel)].filter((i) => i.complete && i.naturalWidth > 0).length === 5, images, { timeout: 20000 }).catch(() => {})
  const getBytes = () => page.evaluate(async (path) => {
    const tab = window.__workspace.useWorkspace.getState().tabs.find((t) => t.path === path)
    return [...(await window.__workspace.getEditor(tab.id).getBytes())]
  }, docx)
  const saved = await getBytes()
  const media = Object.keys((await JSZip.loadAsync(Buffer.from(saved))).files).filter((n) => n.startsWith('word/media/'))
  check('the pasted HEIC is in the document', saved.length !== before && media.length === 5, media.join(', '))
  check('it went in as a JPEG', media.some((n) => /\.jpe?g$/.test(n)) && media.filter((n) => n.endsWith('.heic')).length === 1, media.join(', '))

  for (const [i, depth] of [1, 8].entries()) {
    await paste(tiff({ grayBits: depth }), 'scan.tif', 'image/tiff')
    await page.waitForFunction(
      ([sel, count, width]) => [...document.querySelectorAll(sel)].filter((img) => img.complete && img.naturalWidth === width).length === count,
      [images, i + 1, W - 1],
    )
  }
  const doc = await JSZip.loadAsync(Buffer.from(await getBytes()))
  const scans = await Promise.all(doc.file(/^word\/media\/.*\.png$/i).map((file) => file.async('nodebuffer')))
  for (const depth of [1, 8]) {
    const scan = scans.find((png) => png[24] === depth && png[25] === 0)
    check(`Word stores the ${depth}-bit scan as a grayscale PNG`, scan?.readUInt32BE(16) === W - 1 && scan.readUInt32BE(20) === H)
  }
} finally {
  await done(browser, logs)
}
