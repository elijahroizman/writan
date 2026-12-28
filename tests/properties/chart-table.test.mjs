// Changing a chart's data in the inspector (src/editors/pptx/chartKinds.ts):
//
//   node --test tests/properties/chart-table.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

const { pasted, tableOf, withoutRow, withRow, withSeries } = await import('../../src/editors/pptx/chartKinds.ts')

const series = (name, categories, values, more = {}) => ({ name, categories, values, numeric: false, sizes: [], colors: [], color: '', ...more })
const chart = (all, more = {}) => ({ title: '', kind: null, grouping: 'standard', legend: null, axes: null, grows: true, growsSeries: true, series: all, ...more })
const at = (row, what, s = 0) => ({ row, what, series: s })

test('rows and series say which ones they were', () => {
  const table = tableOf(chart([series('A', ['a', 'b', 'c'], [1, 2, 3]), series('B', ['a', 'b', 'c'], [4, 5, 6])]))
  const less = withoutRow(table, 0)
  assert.deepEqual([less.rows, less.categories, less.series[1].values], [[1, 2], ['b', 'c'], [5, 6]])
  assert.deepEqual(withRow(less, false).rows, [1, 2, null])
  assert.deepEqual(withSeries(table).series.map((s) => s.from), [0, 1, undefined])
})

test('a group goes on when its first row is taken out', () => {
  const table = tableOf(chart([series('A', ['Jan', 'Feb', 'Apr'], [1, 2, 3])], { groups: [['Q1', '', 'Q2']] }))
  assert.deepEqual(withoutRow(table, 0).groups, [['Q1', 'Q2']])
  assert.deepEqual(withoutRow(table, 1).groups, [['Q1', 'Q2']])
  assert.deepEqual(withRow(table, false).groups, [['Q1', '', 'Q2', '']])
})

test('cells pasted into bubbles go in with their sizes', () => {
  const bubbles = (x) => tableOf(chart([series('A', ['1', '2'], [5, 6], { numeric: true, sizes: ['1', '1'] }), series('B', x, [7, 8], { numeric: true, sizes: ['2', '2'] })]))
  const shared = pasted(bubbles(['1', '2']), at(0, 'x'), '10\t50\t3\n20\t60\t4\n30\t70\t5', true)
  assert.deepEqual([shared.categories, shared.series[0].values, shared.series[0].sizes, shared.series[1].values], [['10', '20', '30'], [50, 60, 70], [3, 4, 5], [7, 8, null]])
  // Each with its own x: the second series' cells are after the first's.
  const own = pasted(bubbles(['3', '4']), at(0, 'x', 1), '9\t1\t2', true)
  assert.deepEqual([own.series[1].x, own.series[1].values, own.series[0].x], [['9', '4'], [1, 8], ['1', '2']])
})

test('a stock chart takes no more series than it has', () => {
  const table = tableOf(chart([series('High', ['Mon'], [3]), series('Low', ['Mon'], [1])]))
  const next = pasted(table, at(0, 'value'), '4\t2\t9\n5\t3\t9', false, false)
  assert.deepEqual([next.series.map((s) => s.values), next.categories], [[[4, 5], [2, 3]], ['Mon', 'Category 2']])
  assert.equal(pasted(table, at(0, 'value'), 'many', false), null)
})
