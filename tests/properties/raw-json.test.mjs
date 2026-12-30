// Changes taken out of a welcome as the relay wrote them (src/collab/rawJson.ts).
import assert from 'node:assert/strict'
import test from 'node:test'

const { rawItems } = await import('../../src/collab/rawJson.ts')

test('numbers JavaScript would change stay as they are', () => {
  const ops = ['{"seq":1,"steps":{"value":-0.0}}', '{"seq":2,"steps":[9007199254740993,1.0,1e300]}']
  assert.deepEqual(rawItems(`{"t":"welcome","peers":[{"ops":["no"]}],"ops":[${ops}],"gone":[]}`, 'ops'), ops)
})

test('any JSON comes apart where it should', () => {
  let seed = 7
  const next = (n) => (seed = (seed * 1103515245 + 12345) % 2147483648) % n
  const texts = ['', 'ops', '"', '\\', '\\"', '],[', '}{', 'é😀', ',"ops":[1]']
  const any = (depth) => {
    const kind = next(depth ? 7 : 5)
    if (kind < 2) return texts[next(texts.length)]
    if (kind === 2) return next(100) / 8
    if (kind === 3) return [true, false, null][next(3)]
    if (kind === 4) return next(2) ? [] : {}
    if (kind === 5) return Array.from({ length: next(4) }, () => any(depth - 1))
    return Object.fromEntries(Array.from({ length: next(4) }, () => [texts[next(texts.length)], any(depth - 1)]))
  }
  for (let round = 0; round < 2000; round++) {
    const ops = Array.from({ length: next(5) }, () => any(4))
    const message = { ...Object.fromEntries([1, 2, 3].map((n) => [`${n}${texts[next(texts.length)]}`, any(3)])), ops, last: any(2) }
    const items = rawItems(JSON.stringify(message), 'ops')
    assert.deepEqual(items, ops.map((op) => JSON.stringify(op)))
    assert.deepEqual(rawItems(JSON.stringify(message), 'none'), [])
  }
})
