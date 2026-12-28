// The sums, paths and lists behind a slide's animations (src/editors/pptx/animations):
//
//   node --test tests/properties/slide-animations.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

const at = '../../src/editors/pptx/animations'
const { calculation } = await import(`${at}/formula.ts`)
const { along, reversedPath } = await import(`${at}/motionPath.ts`)
const { closedUp, fitted, movedLever, movedPoint, opened, pointCount, pointKind, readOutline, readPath, simplified, splitLeg, withoutLeg, withoutPoint, withPointKind, writePath } = await import('../../src/engine/freeform/path.ts')
const { pickedRow, placesAfter, rowsOf } = await import(`${at}/rows.ts`)
const { reveal } = await import(`${at}/reveal.ts`)
const { shapedPath } = await import(`${at}/pathShapes.ts`)

const near = (a, b, what) => assert.ok(Math.abs(a - b) < 1e-6, `${what ?? ''} ${a} isn’t ${b}`)

test('PowerPoint’s formulas are worked out', () => {
  const names = { '#ppt_y': 0.5, ppt_y: 0.25, '#ppt_w': 0.2, '#ppt_h': 0.1, $: 0.5 }
  for (const [text, value] of [
    ['1+#ppt_h/2', 1.05],
    ['0-#ppt_w/2', -0.1],
    ['#ppt_y-.03', 0.47],
    ['ppt_y+1', 1.25],
    ['#ppt_y-sin(pi*$)/3', 0.5 - 1 / 3],
    ['(6*min(max(#ppt_w*#ppt_h,.3),1)-7.4)/-.7*#ppt_w', ((6 * 0.3 - 7.4) / -0.7) * 0.2],
    ['-2^2', -4],
    ['2*-3', -6],
    ['1.5E-1', 0.15],
    // Not sums.
    ['', 0], ['1+', 0], ['(1', 0], ['visible', 0], ['1 2', 0], ['1/0', 0],
  ])
    near(calculation(text)(names), value, text)
})

test('a motion path is read as PowerPoint writes it, and written so that it reads the same', () => {
  for (const [text, end] of [
    ['M -3.54167E-6 -4.81481E-6 L 0.39037 -0.00069 ', [0.39037, -0.00069]],
    ['M 0 0 L -0.06445 -0.35093 L -0.3362 -0.40232 L 0 0 Z', [0, 0]],
    ['M 0 0 C 0.1 0 0.2 0.1 0.2 0.2 E', [0.2, 0.2]],
    ['m 0 0 l 0.1 0 0.1 0.1', [0.2, 0.1]],
    ['M0,0L.1,.2', [0.1, 0.2]],
    ['M 0 0 L 0.1 0 L 0.1 0.1 Z', [0, 0]],
  ]) {
    const path = readPath(text)
    along(path, 1.5)(1).forEach((v, i) => near(v, end[i], text))
    assert.deepEqual(writePath(readPath(writePath(path))), writePath(path))
  }
  for (const broken of ['', 'M', 'L 1', 'M 0 0 C 1 2 3', 'Z', 'M 0 0 Z 3 4']) assert.ok(along(readPath(broken), 1)(0.5).every(Number.isFinite), broken)
})

test('something goes as fast all along its path', () => {
  const go = along(readPath('M 0 0 L 0.1 0 L 0.4 0'), 2)
  near(go(0.5)[0], 0.2)
  // On a slide twice as wide as high, a share of its height is half as far.
  near(along(readPath('M 0 0 L 0.1 0 L 0.1 0.2'), 2)(0.5)[0], 0.1)
})

test('changing a path keeps the rest of it', () => {
  const circle = readPath(shapedPath(1, 16 / 9))
  assert.equal(circle.legs.length, 4)
  const more = splitLeg(circle, 1)
  assert.equal(more.legs.length, 5)
  for (const share of [0.1, 0.4, 0.6, 0.9]) along(more, 16 / 9)(share).forEach((v, i) => assert.ok(Math.abs(v - along(circle, 16 / 9)(share)[i]) < 0.002))
  assert.deepEqual(withoutPoint(more, 2).legs.map((l) => l.to), circle.legs.map((l) => l.to))
  // A closed path's start is its end too.
  const moved = movedPoint(circle, 0, [0.1, 0])
  assert.deepEqual([moved.from, moved.legs[3].to], [[0.1, 0], [0.1, 0]])
  const there = along(readPath('M 0 0 C 0.1 0 0.2 0.1 0.2 0.2 L 0.5 0.2'), 1)
  const back = along(reversedPath(readPath('M 0 0 C 0.1 0 0.2 0.1 0.2 0.2 L 0.5 0.2')), 1)
  back(0.3).forEach((v, i) => near(v, there(0.7)[i]))
  assert.deepEqual(simplified([[0, 0], [0.1, 0.0001], [0.2, 0], [0.2, 0.3]], 0.01), [[0, 0], [0.2, 0], [0.2, 0.3]])
})

test('every filter shows nothing first and all of it last, and the other way round going out', () => {
  const filters = ['fade', 'wipe(up)', 'slide(fromLeft)', 'barn(inVertical)', 'box(in)', 'circle(out)', 'diamond(in)', 'plus(in)', 'plus(out)', 'wedge', 'wheel(3)', 'blinds(vertical)', 'checkerboard(down)', 'randombar(horizontal)', 'dissolve', 'strips(upLeft)', 'unknown(x)']
  for (const f of filters) {
    assert.deepEqual(reveal(f, 1, false), {}, f)
    assert.deepEqual(reveal(f, 1, true), { opacity: 0 }, f)
    for (const share of [0, 0.3, 0.99]) for (const out of [false, true]) assert.doesNotMatch(JSON.stringify(reveal(f, share, out)), /NaN|null/, f)
  }
})

const fx = (frame, preset, more = {}) => ({ frame, class: 'entr', preset, subtype: 0, start: 'click', delayMs: 0, durationMs: 500, repeat: 1, markup: '', ...more })

test('a text’s paragraphs are one row, and clicks are counted', () => {
  const rows = rowsOf([{ effects: [fx('2', 10, { paragraphs: [0, 0] }), fx('2', 10, { paragraphs: [1, 1] }), fx('3', 2, { start: 'with' }), fx('2', 10, { paragraphs: [0, 0] })] }, { trigger: '9', effects: [fx('4', 1)] }])
  assert.deepEqual(rows.map((r) => [r.places.length, r.click]), [[2, 1], [1, undefined], [1, 3], [1, undefined]])
  assert.equal(pickedRow(rows, [[0, 1]], ['2']), rows[0])
  // Another shape selected: its own first.
  assert.equal(pickedRow(rows, [[0, 1]], ['4']), rows[3])
  assert.equal(pickedRow(rows, [], []), undefined)
})

test('what’s picked stays picked when others change the list', () => {
  const was = [{ effects: [fx('2', 10), fx('3', 2)] }]
  assert.deepEqual(placesAfter(was, [{ effects: [fx('5', 1), fx('2', 10), fx('3', 2)] }], [[0, 1]]), [[0, 2]])
  assert.deepEqual(placesAfter(was, [{ effects: [fx('2', 10)] }], [[0, 1]]), [])
})

test('points can be smoothed, freed, opened and closed without moving the outline elsewhere', () => {
  const square = readPath('M 0 0 L 1 0 L 1 1 L 0 1 Z')
  const smooth = withPointKind(square, 0, 'smooth')
  assert.equal(pointKind(smooth, 0), 'smooth')
  assert.deepEqual(smooth.legs.map((l) => l.to), square.legs.map((l) => l.to))
  // A straight point's other handle turns but keeps its length; a corner's stays.
  const turned = movedLever(smooth, 0, 1, [0.5, 0], 'straight')
  assert.equal(pointKind(turned, 0), 'straight')
  assert.deepEqual(movedLever(smooth, 0, 1, [0.5, 0], 'corner').legs[3], smooth.legs[3])
  const open = opened(square, 2)
  assert.deepEqual([open.from, open.legs.at(-1).to, open.legs.length, pointCount(open)], [[1, 1], [1, 1], 4, 5])
  assert.deepEqual(closedUp(open), { ...open, closed: true })
  assert.equal(closedUp(readPath('M 0 0 L 1 0 L 1 1')).legs.length, 3)
  assert.deepEqual(withoutLeg(square, 1), [{ from: [1, 1], legs: [{ to: [0, 1] }, { to: [0, 0] }, { to: [1, 0] }], closed: false }])
  assert.deepEqual(withoutLeg(readPath('M 0 0 L 1 0 L 2 0 L 3 0'), 1).map((p) => p.from), [[0, 0], [2, 0]])
  // Without its first point, a closed path starts at the next.
  assert.deepEqual(withoutPoint(square, 0), { from: [1, 0], legs: [{ to: [1, 1] }, { to: [0, 1] }, { to: [1, 0] }], closed: true })
  assert.equal(withoutPoint(readPath('M 0 0 L 1 0'), 0).legs.length, 1)
})

test('a line drawn by hand becomes a few curves close to it', () => {
  const circle = Array.from({ length: 200 }, (_, i) => [100 * Math.cos(i / 32), 100 * Math.sin(i / 32)])
  const path = fitted(circle, 1.5)
  assert.ok(path.legs.length < 40)
  const place = along(path, 1)
  for (let i = 0; i <= 50; i++) assert.ok(Math.abs(Math.hypot(...place(i / 50)) - 100) < 2)
  const corner = fitted([[0, 0], [50, 0], [100, 0], [100, 50], [100, 100]], 1.5)
  assert.deepEqual(corner.legs, [{ to: [100, 0] }, { to: [100, 100] }])
})

test('an outline is read whole or not at all', () => {
  assert.equal(readOutline('M 0 0 L 5 5 Z M 9 9 C 1 1 2 2 3 3').length, 2)
  for (const bad of ['', 'L 5 5', 'M 0 0', 'M 0 0 A 1 1 0 0 1 5 5', 'M 0 0 l 5 5', 'M 0 0 L 5 NaN']) assert.equal(readOutline(bad), null, bad)
})
