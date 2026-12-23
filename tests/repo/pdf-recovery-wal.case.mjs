import '../properties/ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

const {
  PDF_WAL_MAX_IMAGE_BYTES,
  PDF_WAL_VERSION,
  PdfRecoveryJournal,
  decodeWalImage,
  encodeWalImage,
  locatorForAnnot,
  replayPdfWal,
  resolveAnnotLocator,
} = await import('../../src/editors/pdf/recoveryWal.ts')

test('PdfRecoveryJournal drains compact JSON deltas, invalidates, and resets cleanly', () => {
  const journal = new PdfRecoveryJournal()
  assert.equal(journal.takeDelta(), '')

  journal.record({ t: 'rotate', pages: [0], turns: 1 })
  journal.record({ t: 'movePage', from: 0, to: 1 })
  const raw = journal.takeDelta()
  assert.equal(typeof raw, 'string')
  assert.ok(raw.length > 0 && raw.length < 256)
  const parsed = JSON.parse(raw)
  assert.equal(parsed.v, PDF_WAL_VERSION)
  assert.equal(parsed.ops.length, 2)
  assert.deepEqual(parsed.ops[0], { t: 'rotate', pages: [0], turns: 1 })
  assert.deepEqual(parsed.ops[1], { t: 'movePage', from: 0, to: 1 })

  // Second drain without new ops returns empty string.
  assert.equal(journal.takeDelta(), '')

  // Invalidation latches across further records until reset().
  journal.invalidate()
  journal.record({ t: 'rotate', pages: [0], turns: -1 })
  assert.equal(journal.takeDelta(), null)

  journal.reset()
  assert.equal(journal.takeDelta(), '')
  journal.record({ t: 'duplicatePage', page: 0 })
  assert.equal(JSON.parse(journal.takeDelta()).ops.length, 1)
})

test('encodeWalImage enforces PDF_WAL_MAX_IMAGE_BYTES cap and round-trips bytes', () => {
  assert.equal(encodeWalImage(null), undefined)
  assert.equal(encodeWalImage(new ArrayBuffer(0)), undefined)

  const sample = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 1, 2, 3, 250, 255])
  const b64 = encodeWalImage(sample.buffer)
  assert.equal(typeof b64, 'string')
  assert.deepEqual(new Uint8Array(decodeWalImage(b64)), sample)

  const atLimit = new Uint8Array(PDF_WAL_MAX_IMAGE_BYTES)
  assert.equal(typeof encodeWalImage(atLimit), 'string')

  const overLimit = new Uint8Array(PDF_WAL_MAX_IMAGE_BYTES + 1)
  assert.equal(encodeWalImage(overLimit), null)
})

test('stamp image cache is bounded and cleared by clearCache', () => {
  const journal = new PdfRecoveryJournal()
  for (let i = 0; i < 80; i++) {
    journal.rememberStampImage(`id-${i}`, `b64-${i}`)
  }
  // Oldest entries beyond 64 should have been evicted.
  assert.equal(journal.getStampImage('id-0'), undefined)
  assert.equal(journal.getStampImage('id-79'), 'b64-79')
  journal.clearCache()
  assert.equal(journal.getStampImage('id-79'), undefined)
})

test('resolveAnnotLocator matches by exact id, remaps pre-existing UUIDs by field/exportValue/rect', () => {
  const radioA = {
    id: 'new-uuid-a',
    type: 20,
    box: { x: 100, y: 200, w: 12, h: 12 },
    field: { kind: 'radio', name: 'choice', value: '', checked: false, readOnly: false, multiline: false, password: false, fontSize: 12, options: [] },
    raw: { id: 'new-uuid-a', type: 20, rect: { origin: { x: 100, y: 200 }, size: { width: 12, height: 12 } }, exportValue: 'Yes' },
  }
  const radioB = {
    id: 'new-uuid-b',
    type: 20,
    box: { x: 140, y: 200, w: 12, h: 12 },
    field: { kind: 'radio', name: 'choice', value: '', checked: false, readOnly: false, multiline: false, password: false, fontSize: 12, options: [] },
    raw: { id: 'new-uuid-b', type: 20, rect: { origin: { x: 140, y: 200 }, size: { width: 12, height: 12 } }, exportValue: 'No' },
  }
  const idMap = new Map()
  const oldLoc = locatorForAnnot({
    ...radioB,
    id: 'old-uuid-b',
    raw: { ...radioB.raw, id: 'old-uuid-b' },
  })
  const matched = resolveAnnotLocator([radioA, radioB], oldLoc, idMap)
  assert.equal(matched?.id, 'new-uuid-b')
  assert.equal(idMap.get('old-uuid-b'), 'new-uuid-b')

  // Subsequent lookup uses cached idMap even after rect moved.
  const movedB = { ...radioB, box: { x: 300, y: 400, w: 12, h: 12 } }
  const remapped = resolveAnnotLocator([radioA, movedB], oldLoc, idMap)
  assert.equal(remapped?.id, 'new-uuid-b')
})

test('replayPdfWal replays page, annotation, and form ops sequentially and handles corrupted deltas safely', async () => {
  let pages = [
    { key: 10, width: 612, height: 792, rotation: 0 },
    { key: 20, width: 612, height: 792, rotation: 0 },
  ]
  const annotsByKey = new Map([
    [
      10,
      [
        {
          id: 'fresh-widget-id',
          type: 20,
          box: { x: 50, y: 50, w: 120, h: 20 },
          field: { kind: 'text', name: 'FullName', value: '', checked: false, readOnly: false, multiline: false, password: false, fontSize: 12, options: [] },
          raw: { id: 'fresh-widget-id', type: 20, rect: { origin: { x: 50, y: 50 }, size: { width: 120, height: 20 } } },
        },
      ],
    ],
    [20, []],
  ])
  let nextKey = 30
  const calls = []
  const fakeEngine = {
    async call(method, args) {
      calls.push([method, args])
      switch (method) {
        case 'createAnnotation': {
          const [key, annot] = args
          const id = annot.id || 'gen-id'
          annotsByKey.get(key).push({
            id,
            type: annot.type,
            box: { x: annot.rect.origin.x, y: annot.rect.origin.y, w: annot.rect.size.width, h: annot.rect.size.height },
            raw: { ...annot, id },
          })
          return id
        }
        case 'annotations':
          return annotsByKey.get(args[0]) ?? []
        case 'updateAnnotation': {
          const [key, annot] = args
          const list = annotsByKey.get(key)
          const idx = list.findIndex((a) => a.id === annot.id)
          list[idx] = {
            ...list[idx],
            box: { x: annot.rect.origin.x, y: annot.rect.origin.y, w: annot.rect.size.width, h: annot.rect.size.height },
            raw: annot,
          }
          return undefined
        }
        case 'removeAnnotation': {
          const [key, annot] = args
          const list = annotsByKey.get(key)
          annotsByKey.set(key, list.filter((a) => a.id !== annot.id))
          return 1
        }
        case 'setField': {
          const [key, raw, val] = args
          const a = annotsByKey.get(key).find((x) => x.id === raw.id)
          if ('text' in val) a.field.value = val.text
          return undefined
        }
        case 'drawField':
          return [args[0]]
        case 'rotate': {
          const [keys, turns] = args
          pages = pages.map((p) => (keys.includes(p.key) ? { ...p, rotation: (((p.rotation + turns) % 4) + 4) % 4 } : p))
          return pages
        }
        case 'move': {
          const [key, to] = args
          const from = pages.findIndex((p) => p.key === key)
          const [moved] = pages.splice(from, 1)
          pages.splice(to, 0, moved)
          return [...pages]
        }
        case 'insertBlank': {
          const [at, width, height] = args
          const key = nextKey++
          annotsByKey.set(key, [])
          pages.splice(at, 0, { key, width, height, rotation: 0 })
          return [...pages]
        }
        case 'deletePages': {
          const [keys] = args
          pages = pages.filter((p) => !keys.includes(p.key))
          return { pages: [...pages], token: 1 }
        }
        default:
          throw new Error(`unexpected method ${method}`)
      }
    },
  }

  const delta1 = JSON.stringify({
    v: PDF_WAL_VERSION,
    ops: [
      {
        t: 'createAnnot',
        page: 0,
        annot: { id: 'hl-1', type: 9, pageIndex: 0, rect: { origin: { x: 10, y: 20 }, size: { width: 80, height: 12 } } },
      },
      {
        t: 'setField',
        page: 0,
        target: { id: 'old-widget-id', type: 20, rect: { x: 50, y: 50, w: 120, h: 20 }, fieldName: 'FullName' },
        value: { text: 'Ada Lovelace' },
      },
      { t: 'rotate', pages: [0], turns: 1 },
      { t: 'movePage', from: 0, to: 1 },
      { t: 'insertBlank', at: 2, width: 612, height: 792 },
    ],
  })

  const res = await replayPdfWal(fakeEngine, pages, [delta1])
  assert.equal(res.failed, false)
  assert.equal(res.applied, 5)
  assert.equal(res.pages.length, 3)
  assert.equal(res.pages[1].key, 10)
  assert.equal(res.pages[1].rotation, 1)
  assert.equal(annotsByKey.get(10).find((a) => a.id === 'fresh-widget-id').field.value, 'Ada Lovelace')
  assert.ok(annotsByKey.get(10).some((a) => a.id === 'hl-1'))

  // Corrupted delta stops cleanly without throwing.
  const warnOrig = console.warn
  console.warn = () => {}
  try {
    const bad = await replayPdfWal(fakeEngine, res.pages, ['{not valid json', delta1])
    assert.equal(bad.failed, true)
    assert.equal(bad.applied, 0)
  } finally {
    console.warn = warnOrig
  }
})

test('a list option that was unpicked is replayed as unpicked', async () => {
  const rect = { x: 10, y: 20, w: 30, h: 40 }
  const calls = []
  const engine = {
    call: async (method, args) => {
      if (method === 'annotations') return [{ id: 'list', type: 20, box: rect, field: { name: 'Topics' }, raw: { id: 'list', type: 20 } }]
      if (method === 'setField') calls.push([method, args[2]])
    },
  }
  const op = (value) => JSON.stringify({ v: PDF_WAL_VERSION, ops: [{ t: 'setField', page: 0, target: { id: 'list', type: 20, rect, fieldName: 'Topics' }, value }] })
  const pages = [{ key: 10, width: 612, height: 792, rotation: 0 }]
  const res = await replayPdfWal(engine, pages, [op({ option: 1, selected: false }), op({ option: 2 })])
  assert.equal(res.failed, false)
  assert.deepEqual(calls, [['setField', { option: 1, selected: false }], ['setField', { option: 2 }]])
})

test('ambiguous file annotations cannot be remapped or removed', async () => {
  const box = { x: 10, y: 20, w: 30, h: 40 }
  const annot = (id, x = box.x) => ({ id, type: 3, box: { ...box, x }, raw: { id, type: 3, contents: 'same' } })
  const target = locatorForAnnot(annot('old-second'))
  for (const x of [10, 10.25]) {
    const list = [annot('fresh-first'), annot('fresh-second', x)]
    const ids = new Map()
    assert.equal(resolveAnnotLocator(list, target, ids), null)
    assert.equal(ids.size, 0)
    assert.equal(resolveAnnotLocator(list, { ...target, id: 'fresh-second' }, ids), list[1])
    const calls = []
    const engine = { async call(method) { calls.push(method); return list } }
    const result = await replayPdfWal(engine, [{ key: 1 }], [JSON.stringify({ v: 1, ops: [{ t: 'removeAnnot', page: 0, target }] })])
    assert.equal(result.failed, true)
    assert.equal(result.applied, 0)
    assert.deepEqual(calls, ['annotations'])
  }
})

test('invalid operations stop replay without throwing or applying later edits', async () => {
  const rotate = { t: 'rotate', pages: [0], turns: 1 }
  const pages = [{ key: 1 }]
  for (const op of [null, false, 1, 'rotate', [], {}, { t: 'unknown' }, { ...rotate, turns: null },
    { t: 'removeAnnot', page: 0, target: {} }, { t: 'createAnnot', page: 0, annot: null },
    { t: 'insertBlank', at: 1, width: 10 }, { t: 'deletePages', indices: [0, 0] }]) {
    const calls = []
    const engine = { async call(method) { calls.push(method); return pages } }
    const result = await replayPdfWal(engine, pages, [JSON.stringify({ v: 1, ops: [rotate, op, rotate] })])
    assert.deepEqual(result, { pages, applied: 1, failed: true })
    assert.deepEqual(calls, ['rotate'])
  }
  const failed = await replayPdfWal({}, pages, ['{"v":1,"ops":[null]}'])
  assert.deepEqual(failed, { pages, applied: 0, failed: true })
})

test('session annotation identity survives a journal drain but never crosses pages or files', () => {
  const journal = new PdfRecoveryJournal()
  assert.equal(journal.createdHere(10, 'file-note'), false)
  journal.rememberCreated(10, 'note')
  journal.reset()
  assert.equal(journal.createdHere(10, 'note'), true)
  assert.equal(journal.createdHere(11, 'note'), false)
  journal.clearCache()
  assert.equal(journal.createdHere(10, 'note'), false)
})

test('a duplicated page gets the names its fields had', async () => {
  const calls = []
  const pages = [{ key: 1 }]
  const engine = { async call(method, args) { calls.push([method, ...args]); return { pages: [{ key: 1 }, { key: 2 }], names: {} } } }
  const replay = (op) => replayPdfWal(engine, pages, [JSON.stringify({ v: 1, ops: [op] })])
  assert.equal((await replay({ t: 'duplicatePage', page: 0, names: { Name: 'Name_2' } })).pages.length, 2)
  assert.equal((await replay({ t: 'duplicatePage', page: 0 })).failed, false)
  assert.deepEqual(calls, [['duplicate', 1, { Name: 'Name_2' }], ['duplicate', 1, undefined]])
  assert.equal((await replay({ t: 'duplicatePage', page: 0, names: { Name: 2 } })).failed, true)
})

test('comment edits replay on the marks they were made on, and only put back what was taken away', async () => {
  const annot = (id, num, contents, x) => ({ id, num, type: 1, box: { x, y: 0, w: 20, h: 20 }, raw: { id, type: 1, contents, rect: { origin: { x, y: 0 }, size: { width: 20, height: 20 } } } })
  // Names given when the file was opened again, so the journal's are found by what the marks say.
  const list = [annot('new-a', 5, 'first', 0), annot('new-b', 6, 'second', 50)]
  const target = (a, id) => ({ ...locatorForAnnot(a), id })
  const [a, b] = [target(list[0], 'old-a'), target(list[1], 'old-b')]
  const reply = { id: 'r', author: 'Eli', contents: 'yes', date: 'D:20261222' }
  const removed = { marks: [{ id: 'new-b', num: 6 }], moved: [] }
  const calls = []
  const engine = {
    async call(method, args) {
      if (method === 'annotations') return list
      calls.push([method, ...args.slice(1)])
      return method === 'removeMarks' ? removed : undefined
    },
  }
  const pages = [{ key: 1 }]
  const ops = [
    { t: 'setNote', page: 0, target: a, text: { contents: 'changed' } },
    { t: 'addReply', page: 0, target: a, reply },
    { t: 'removeMarks', page: 0, targets: [b], removal: 7 },
    { t: 'restoreMarks', page: 0, removal: 7 },
  ]
  const journal = new PdfRecoveryJournal()
  for (const op of ops) journal.record(op)
  assert.equal(journal.canRestore(7), true)
  assert.deepEqual(await replayPdfWal(engine, pages, [journal.takeDelta()]), { pages, applied: 4, failed: false })
  assert.deepEqual(calls, [
    ['setNote', { id: 'new-a', num: 5 }, { contents: 'changed' }],
    ['addReply', { id: 'new-a', num: 5 }, reply],
    ['removeMarks', [{ id: 'new-b', num: 6 }]],
    ['restoreMarks', removed],
  ])
  // A snapshot doesn't have the mark any more, so the journal can't put it back.
  journal.reset()
  assert.equal(journal.canRestore(7), false)
  assert.equal((await replayPdfWal(engine, pages, [JSON.stringify({ v: 1, ops: [ops[3]] })])).failed, true)
  journal.invalidate()
  journal.record(ops[2])
  assert.equal(journal.canRestore(7), false)
  for (const op of [{ ...ops[0], text: { contents: 1 } }, { ...ops[1], reply: { ...reply, id: '' } }, { ...ops[2], targets: [] }, { ...ops[3], removal: -1 }]) {
    assert.equal((await replayPdfWal(engine, pages, [JSON.stringify({ v: 1, ops: [op] })])).failed, true)
  }
})
