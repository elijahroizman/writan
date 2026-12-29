import '../properties/ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

const { ToolError } = await import('../../src/collab/agents/common.ts')
const { wordTool } = await import('../../src/collab/agents/word.ts')
const { slidesTool } = await import('../../src/collab/agents/slides.ts')

let decodeGate = async () => {}
let decodes = 0
globalThis.Image = class {
  naturalWidth = 100
  naturalHeight = 100
  decode() {
    decodes++
    return decodeGate()
  }
}

const PNG = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=='
const PNG_BYTES = Buffer.from(PNG, 'base64')
const closed = (err) => err instanceof ToolError && err.message === 'The document closed.'

function wordEngine() {
  const e = {
    disposed: false,
    inserted: 0,
    state: {},
    doc: {
      paragraphs: () => JSON.stringify([{ path: [0], text: 'First paragraph.' }]),
      insertImage() {
        e.inserted++
        return 1
      },
    },
    run() {},
    refresh() {},
    dispose() {
      e.disposed = true
    },
  }
  return e
}

function slidesEngine() {
  const e = {
    disposed: false,
    inserted: 0,
    width: 1280,
    height: 720,
    slides: [{}],
    state: { editing: null },
    doc: {
      elements: () => JSON.stringify([{ id: '7', type: 'image', name: 'Picture', x: 0, y: 0, width: 100, height: 100, rotation: 0, flipHorizontal: false, flipVertical: false, text: '' }]),
      insertImage() {
        e.inserted++
        return '7'
      },
    },
    run() {},
    refresh() {},
    dispose() {
      e.disposed = true
    },
  }
  return e
}

/** The picture's download, which starts and then waits for `finish`. */
function heldDownload() {
  const real = globalThis.fetch
  let markStarted
  const started = new Promise((resolve) => (markStarted = resolve))
  let finish
  const release = new Promise((resolve) => (finish = resolve))
  globalThis.fetch = async () => {
    markStarted()
    return (await release) ? new Response(PNG_BYTES) : new Response(null, { status: 404 })
  }
  return { url: 'https://example.com/picture.png', started, finish: (ok = true) => finish(ok), close: () => (globalThis.fetch = real) }
}

// `ok` false makes the download or the decode fail after the document closes: the agent still hears it closed.
async function closedDuringDownload(kind, ok) {
  const download = heldDownload()
  try {
    const e = kind === 'word' ? wordEngine() : slidesEngine()
    const args = kind === 'word' ? { after: 0, url: download.url } : { slide: 1, url: download.url }
    decodes = 0
    const pending = kind === 'word' ? wordTool(e, 'add_picture', args, true) : slidesTool(e, 'add_picture', args, true)
    await download.started
    e.dispose()
    const rejection = assert.rejects(pending, closed)
    download.finish(ok)
    await rejection
    // A closed document stops at the download: the picture is never decoded.
    assert.equal(decodes, 0)
    assert.equal(e.inserted, 0)
  } finally {
    download.close()
  }
}

test('Word add_picture refuses a document closed while its picture downloads', async () => {
  await closedDuringDownload('word', true)
})

test('Word add_picture inserts a picture while the document stays open', async () => {
  const e = wordEngine()
  const answer = await wordTool(e, 'add_picture', { after: 0, data: PNG }, true)
  assert.equal(answer.text, 'Put the picture in as paragraph 1.')
  assert.equal(e.inserted, 1)
})

test('PowerPoint add_picture refuses a document closed while its picture downloads', async () => {
  await closedDuringDownload('slides', true)
})

test('PowerPoint add_picture inserts a picture while the document stays open', async () => {
  const e = slidesEngine()
  const answer = await slidesTool(e, 'add_picture', { slide: 1, data: PNG }, true)
  assert.equal(answer.text, 'Added picture "7" on slide 1.')
  assert.equal(e.inserted, 1)
})

test('add_picture refuses an http address before trying it', async () => {
  const e = wordEngine()
  await assert.rejects(wordTool(e, 'add_picture', { after: 0, url: 'http://example.com/picture.png' }, true), /Give an https address/)
})
