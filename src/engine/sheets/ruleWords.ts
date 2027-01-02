// What conditional formatting rules are called, in the inspector and the layout check.

import type { RuleSpec } from './engine'

/** The rules the inspector offers, each a `cfRule` type with what tells it apart. */
export const CHOICES: { value: string; label: string; spec: Partial<RuleSpec> }[] = [
  { value: 'greaterThan', label: 'Greater than', spec: { kind: 'cellIs', operator: 'greaterThan' } },
  { value: 'lessThan', label: 'Less than', spec: { kind: 'cellIs', operator: 'lessThan' } },
  { value: 'between', label: 'Between', spec: { kind: 'cellIs', operator: 'between' } },
  { value: 'equal', label: 'Equal to', spec: { kind: 'cellIs', operator: 'equal' } },
  { value: 'notEqual', label: 'Not equal to', spec: { kind: 'cellIs', operator: 'notEqual' } },
  { value: 'greaterThanOrEqual', label: 'At least', spec: { kind: 'cellIs', operator: 'greaterThanOrEqual' } },
  { value: 'lessThanOrEqual', label: 'At most', spec: { kind: 'cellIs', operator: 'lessThanOrEqual' } },
  { value: 'notBetween', label: 'Not between', spec: { kind: 'cellIs', operator: 'notBetween' } },
  { value: 'containsText', label: 'Text contains', spec: { kind: 'containsText' } },
  { value: 'notContainsText', label: 'Text doesn’t contain', spec: { kind: 'notContainsText' } },
  { value: 'beginsWith', label: 'Text begins with', spec: { kind: 'beginsWith' } },
  { value: 'endsWith', label: 'Text ends with', spec: { kind: 'endsWith' } },
  { value: 'containsBlanks', label: 'Blank', spec: { kind: 'containsBlanks' } },
  { value: 'notContainsBlanks', label: 'Not blank', spec: { kind: 'notContainsBlanks' } },
  { value: 'duplicateValues', label: 'Duplicates', spec: { kind: 'duplicateValues' } },
  { value: 'uniqueValues', label: 'Unique values', spec: { kind: 'uniqueValues' } },
  { value: 'top', label: 'Top', spec: { kind: 'top10', bottom: false } },
  { value: 'bottom', label: 'Bottom', spec: { kind: 'top10', bottom: true } },
  { value: 'above', label: 'Above average', spec: { kind: 'aboveAverage', below: false } },
  { value: 'below', label: 'Below average', spec: { kind: 'aboveAverage', below: true } },
  { value: 'expression', label: 'Formula', spec: { kind: 'expression' } },
  { value: 'colorScale', label: 'Color scale', spec: { kind: 'colorScale' } },
  { value: 'dataBar', label: 'Data bar', spec: { kind: 'dataBar' } },
  { value: 'iconSet', label: 'Icons', spec: { kind: 'iconSet' } },
]

/** Excel's sets of icons, by its names. Those with `newer` are only in rules Excel 2010 and later wrote. */
export const ICON_SETS: { value: string; label: string; newer?: boolean }[] = [
  { value: '3Arrows', label: '3 arrows' },
  { value: '3ArrowsGray', label: '3 arrows, gray' },
  { value: '3Triangles', label: '3 triangles', newer: true },
  { value: '4Arrows', label: '4 arrows' },
  { value: '4ArrowsGray', label: '4 arrows, gray' },
  { value: '5Arrows', label: '5 arrows' },
  { value: '5ArrowsGray', label: '5 arrows, gray' },
  { value: '3TrafficLights1', label: '3 traffic lights' },
  { value: '3TrafficLights2', label: '3 traffic lights, framed' },
  { value: '3Signs', label: '3 signs' },
  { value: '4TrafficLights', label: '4 traffic lights' },
  { value: '4RedToBlack', label: '4 circles, red to black' },
  { value: '3Symbols', label: '3 symbols, in circles' },
  { value: '3Symbols2', label: '3 symbols' },
  { value: '3Flags', label: '3 flags' },
  { value: '3Stars', label: '3 stars', newer: true },
  { value: '4Rating', label: '4 bars' },
  { value: '5Rating', label: '5 bars' },
  { value: '5Quarters', label: '5 quarters' },
  { value: '5Boxes', label: '5 boxes', newer: true },
]

export function choiceOf(r: RuleSpec) {
  if (r.kind === 'cellIs') return r.operator
  if (r.kind === 'top10') return r.bottom ? 'bottom' : 'top'
  if (r.kind === 'aboveAverage') return r.below ? 'below' : 'above'
  return r.kind
}

/** A rule in a few words: `Greater than 4`, `Top 10%`, `Color scale`. */
export function describe(r: RuleSpec) {
  const choice = CHOICES.find((c) => c.value === choiceOf(r))
  if (!choice) return r.kind.replace(/([A-Z])/g, ' $1').replace(/^./, (c) => c.toUpperCase()).trim()
  if (r.kind === 'cellIs') return r.operator.endsWith('etween') ? `${choice.label} ${r.value1} and ${r.value2}` : `${choice.label} ${r.value1}`
  if (['containsText', 'notContainsText', 'beginsWith', 'endsWith'].includes(r.kind)) return `${choice.label} “${r.text}”`
  if (r.kind === 'top10') return `${choice.label} ${r.rank}${r.percent ? '%' : ''}`
  if (r.kind === 'expression') return r.value1
  if (r.icons) return ICON_SETS.find((s) => s.value === r.icons!.set)?.label ?? choice.label
  return choice.label
}
