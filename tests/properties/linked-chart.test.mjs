// Which chart a link in Word or PowerPoint finds after its workbook changed (src/links/findChart.ts):
//
//   node --test tests/properties/linked-chart.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

const { findLinkedChart, rememberChart } = await import('../../src/links/findChart.ts')

const chart = (title, cells, number, id) => ({ title, cells, number, id })
const finds = (now, was, at) => findLinkedChart(now, rememberChart(was[at], at))

test('a chart with an id is found whatever happened to it, and no other is', () => {
  const [a, b] = [chart('Sales', 'S!$B$2', 2, '{A}'), chart('Costs', 'S!$C$2', 3, '{B}')]
  const renamed = { ...a, title: 'Revenue', cells: 'S!$F$9' }
  assert.equal(finds([chart('Sales', 'S!$B$2', 4, '{C}'), b, renamed], [a, b], 0), 2, 'renamed, moved, and another took its title and cells')
  assert.equal(finds([chart('Sales', 'S!$B$2', 2, '{C}'), b], [a, b], 0), null, 'deleted, and another is just like it')
  assert.equal(finds([chart('Costs', 'S!$C$2', 1), chart('Revenue', 'S!$B$2', 2)], [a, b], 0), 1, 'an app saved it without the ids')
  assert.equal(finds([a, { ...renamed, id: '{A}' }], [a, b], 0), 0, 'an app copied the id along')
})

test('without an id, two of its number, title and cells have to be the same', () => {
  const [a, b, c] = [chart('Sales', 'S!$B$2', 2), chart('Costs', 'S!$C$2', 3), chart(null, 'S!$D$2', 4)]
  const was = [a, b, c]
  assert.equal(finds([b, { ...a, title: 'Revenue' }], was, 0), 1, 'renamed')
  assert.equal(finds([{ ...a, title: 'Revenue', id: '{A}' }], was, 0), 0, 'renamed in Excel, which gives it an id')
  assert.equal(finds([chart('Sales', 'S!$B$2', 5), { ...a, title: 'Revenue' }], was, 0), 1, 'renamed, and another took its title and cells')
  assert.equal(finds([chart('Rent', 'S!$C$9', 2), b], was, 0), null, 'deleted, and a new one got its number')
  assert.equal(finds([{ ...b, number: 2 }, { ...c, number: 3 }], was, 1), 0, 'another app numbered them again')
  assert.equal(finds([chart(null, 'S!$E$2', 4)], was, 2), null, 'neither has a title, which says nothing')
  assert.equal(finds([chart('Sales', 'S!$B$2', 7), chart('Sales', 'S!$B$2', 8)], was, 0), null, 'two could be it')
})

test('links from older Writans find what they did, unless two charts could be it', () => {
  const now = [chart('Costs', 'S!$C$2', 3), chart('Sales', 'S!$B$2', 2), chart(null, 'S!$D$2', 4)]
  assert.equal(findLinkedChart(now, { chartIndex: 1, chartTitle: 'Sales' }), 1)
  assert.equal(findLinkedChart(now, { chartIndex: 0, chartTitle: 'Sales' }), 1)
  assert.equal(findLinkedChart(now, { chartIndex: 2 }), 2)
  assert.equal(findLinkedChart(now, { chartIndex: 0, chartTitle: 'Rent' }), null)
  assert.equal(findLinkedChart([now[0], now[1], now[1]], { chartIndex: 2, chartTitle: 'Sales' }), 2)
  assert.equal(findLinkedChart([now[0], now[1], now[1]], { chartIndex: 0, chartTitle: 'Sales' }), null)
  assert.equal(findLinkedChart([], { chartIndex: 0 }), null)
})
