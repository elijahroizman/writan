import '../properties/ts-loader.mjs'
import assert from 'node:assert/strict'
import { createServer } from 'node:http'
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

function holdDecode() {
  let markStarted
  const started = new Promise((resolve) => (markStarted = resolve))
  let finish
  let fail
  const gate = new Promise((resolve, reject) => {
    finish = resolve
    fail = reject
  })
  decodeGate = () => {
    markStarted()
    return gate
  }
  return {
    started,
    finish: (ok = true) => {
      if (ok) finish()
      else fail(new Error('Not a picture'))
      decodeGate = async () => {}
    },
  }
}

async function heldPictureServer() {
  let markStarted
  const started = new Promise((resolve) => (markStarted = resolve))
  let finish
  const release = new Promise((resolve) => (finish = resolve))
  const server = createServer((req, res) => {
    markStarted()
    release.then((ok) => {
      if (!ok) {
        res.writeHead(404)
        res.end()
        return
      }
      res.writeHead(200, { 'content-type': 'image/png', 'content-length': PNG_BYTES.length })
      res.end(PNG_BYTES)
    })
  })
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(0, '127.0.0.1', resolve)
  })
  return {
    url: `http://127.0.0.1:${server.address().port}/picture.png`,
    started,
    finish: (ok = true) => finish(ok),
    close: async () => {
      server.closeAllConnections()
      await new Promise((resolve) => server.close(resolve))
    },
  }
}

// `ok` false makes the download or the decode fail after the document closes: the agent still hears it closed.
async function closedDuringDownload(kind, ok) {
  const server = await heldPictureServer()
  try {
    const e = kind === 'word' ? wordEngine() : slidesEngine()
    const args = kind === 'word' ? { after: 0, url: server.url } : { slide: 1, url: server.url }
    decodes = 0
    const pending = kind === 'word' ? wordTool(e, 'add_picture', args, true) : slidesTool(e, 'add_picture', args, true)
    await server.started
    e.dispose()
    const rejection = assert.rejects(pending, closed)
    server.finish(ok)
    await rejection
    // A closed document stops at the download: the picture is never decoded.
    assert.equal(decodes, 0)
    assert.equal(e.inserted, 0)
  } finally {
    server.finish()
    await server.close()
  }
}

async function closedDuringScaling(kind, ok) {
  const e = kind === 'word' ? wordEngine() : slidesEngine()
  const args = kind === 'word' ? { after: 0, data: PNG } : { slide: 1, data: PNG }
  const hold = holdDecode()
  const pending = kind === 'word' ? wordTool(e, 'add_picture', args, true) : slidesTool(e, 'add_picture', args, true)
  await hold.started
  e.dispose()
  const rejection = assert.rejects(pending, closed)
  hold.finish(ok)
  await rejection
  assert.equal(e.inserted, 0)
}

test('Word add_picture refuses a document closed while its picture downloads', async () => {
  await closedDuringDownload('word', true)
})

test('Word add_picture says the document closed when the download fails after it closes', async () => {
  await closedDuringDownload('word', false)
})

test('Word add_picture refuses a document closed while its picture scales', async () => {
  await closedDuringScaling('word', true)
})

test('Word add_picture says the document closed when decoding fails after it closes', async () => {
  await closedDuringScaling('word', false)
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

test('PowerPoint add_picture says the document closed when the download fails after it closes', async () => {
  await closedDuringDownload('slides', false)
})

test('PowerPoint add_picture refuses a document closed while its picture scales', async () => {
  await closedDuringScaling('slides', true)
})

test('PowerPoint add_picture says the document closed when decoding fails after it closes', async () => {
  await closedDuringScaling('slides', false)
})

test('PowerPoint add_picture inserts a picture while the document stays open', async () => {
  const e = slidesEngine()
  const answer = await slidesTool(e, 'add_picture', { slide: 1, data: PNG }, true)
  assert.equal(answer.text, 'Added picture "7" on slide 1.')
  assert.equal(e.inserted, 1)
})
