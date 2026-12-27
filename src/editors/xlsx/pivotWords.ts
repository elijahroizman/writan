// What the PivotTable controls call things, and what a filter's menu offers for a field.

import type { PivotField, PivotFunction, PivotView } from '../../engine/sheets/pivot'
import { VALUES } from '../../engine/sheets/pivot'
import type { FilterChoice } from './SortFilter'

export const FUNCTIONS: { value: PivotFunction; label: string }[] = [
  { value: 'sum', label: 'Sum' },
  { value: 'count', label: 'Count' },
  { value: 'average', label: 'Average' },
  { value: 'max', label: 'Max' },
  { value: 'min', label: 'Min' },
  { value: 'product', label: 'Product' },
  { value: 'countNums', label: 'Count numbers' },
  { value: 'stdDev', label: 'Standard deviation of a sample' },
  { value: 'stdDevP', label: 'Standard deviation' },
  { value: 'var', label: 'Variance of a sample' },
  { value: 'varP', label: 'Variance' },
]

/** How values show. `base`: against a field's items, and `item`: one of them. */
export const SHOW_AS: { value: string; label: string; base?: boolean; item?: boolean }[] = [
  { value: 'normal', label: 'As they are' },
  { value: 'percentOfTotal', label: '% of grand total' },
  { value: 'percentOfCol', label: '% of column total' },
  { value: 'percentOfRow', label: '% of row total' },
  { value: 'percent', label: '% of an item', base: true, item: true },
  { value: 'percentOfParentRow', label: '% of parent row total' },
  { value: 'percentOfParentCol', label: '% of parent column total' },
  { value: 'percentOfParent', label: '% of parent total', base: true },
  { value: 'difference', label: 'Difference from an item', base: true, item: true },
  { value: 'percentDiff', label: '% difference from an item', base: true, item: true },
  { value: 'runTotal', label: 'Running total', base: true },
  { value: 'percentOfRunningTotal', label: '% running total', base: true },
  { value: 'rankAscending', label: 'Rank, smallest first', base: true },
  { value: 'rankDescending', label: 'Rank, largest first', base: true },
  { value: 'index', label: 'Index' },
]

export const UNITS: { value: string; label: string }[] = [
  { value: 'years', label: 'Years' },
  { value: 'quarters', label: 'Quarters' },
  { value: 'months', label: 'Months' },
  { value: 'days', label: 'Days' },
  { value: 'hours', label: 'Hours' },
  { value: 'minutes', label: 'Minutes' },
  { value: 'seconds', label: 'Seconds' },
]

const NAMES: [string, string, (0 | 1 | 2)?][] = [
  ['Equal', 'Is'],
  ['NotEqual', 'Is not'],
  ['Contains', 'Contains'],
  ['NotContains', 'Doesn’t contain'],
  ['BeginsWith', 'Begins with'],
  ['EndsWith', 'Ends with'],
  ['GreaterThan', 'Greater than'],
  ['GreaterThanOrEqual', 'At least'],
  ['LessThan', 'Less than'],
  ['LessThanOrEqual', 'At most'],
  ['Between', 'Between', 2],
  ['NotBetween', 'Not between', 2],
]
const DATES: [string, string, (0 | 1 | 2)?][] = [
  ['dateEqual', 'On'],
  ['dateOlderThan', 'Before'],
  ['dateNewerThan', 'After'],
  ['dateBetween', 'Between', 2],
  ['dateNotEqual', 'Not on'],
  ...(['today', 'yesterday', 'tomorrow', 'thisWeek', 'lastWeek', 'nextWeek', 'thisMonth', 'lastMonth', 'nextMonth', 'thisQuarter', 'lastQuarter', 'nextQuarter', 'thisYear', 'lastYear', 'nextYear', 'yearToDate'] as const).map((k): [string, string, 0] => [
    k,
    k.replace(/[A-Z]/g, (c) => ` ${c.toLowerCase()}`).replace(/^./, (c) => c.toUpperCase()),
    0,
  ]),
]
const TOTALS: [string, string, (0 | 1 | 2)?][] = [
  ['count', 'Top items'],
  ['countBottom', 'Bottom items'],
  ['percent', 'Top items, by percent'],
  ['sum', 'Top items, up to a sum'],
  ['valueEqual', 'Total is'],
  ['valueGreaterThan', 'Total greater than'],
  ['valueGreaterThanOrEqual', 'Total at least'],
  ['valueLessThan', 'Total less than'],
  ['valueLessThanOrEqual', 'Total at most'],
  ['valueBetween', 'Total between', 2],
]

/** The conditions a field can be filtered by. */
export function filterChoices(view: PivotView, field: PivotField): FilterChoice[] {
  const placed = field.area === 'rows' || field.area === 'columns'
  const of = (list: typeof NAMES, more = {}) => list.map(([value, label, values]) => ({ value, label, values, ...more }))
  return [
    { value: '', label: 'Any value' },
    ...(!placed ? [] : field.dates && !field.groups ? of(DATES) : of(NAMES).map((c) => ({ ...c, value: `caption${c.value}` }))),
    ...(placed && view.values.length ? of(TOTALS, { measured: true }) : []),
  ]
}

export const fieldName = (view: PivotView, field: number) => (field === VALUES ? 'Values' : (view.fields[field]?.name ?? ''))
