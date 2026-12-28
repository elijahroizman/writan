// The animations people can add, by PowerPoint's names and numbers, and what each writes. Any other one in a
// file still plays from its own markup (markup.ts), and has a name here where PowerPoint gives it one.

import type { SlideEffect } from '../../../engine/slides/engine'
import { hexOf, type Palette } from './colors'
import { readEffect } from './markup'
import { shapedPath } from './pathShapes'

export type EffectClass = 'entr' | 'emph' | 'exit' | 'path'

export const CLASSES: { value: EffectClass; label: string }[] = [
  { value: 'entr', label: 'Entrance' },
  { value: 'emph', label: 'Emphasis' },
  { value: 'exit', label: 'Exit' },
  { value: 'path', label: 'Motion path' },
]

interface Choice {
  value: string
  label: string
}

/** What can be set about an effect. */
interface Look {
  /** One of its kind's `choices`. */
  choice?: string
  /** How much, in its `amount`'s unit. */
  amount?: number
  /** `RRGGBB`. */
  color?: string
  ms?: number
  /** The slide's width over its height, for a path. */
  aspect?: number
}

export interface EffectKind {
  class: EffectClass
  /** PowerPoint's number for it. A motion path's is its choice's. */
  preset: number
  label: string
  ms: number
  choices?: { label: string; options: Choice[] }
  amount?: { label: string; suffix: string; min: number; max: number; usual: number }
  color?: boolean
  /** It changes only text. */
  text?: boolean
  make: (look: Required<Look>) => string
}

// ── Markup

const NS = 'xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"'

interface Run {
  /** When it starts and how long it takes, in milliseconds. */
  at?: number
  ms: number | 'indefinite'
  /** More attributes of its `p:cTn`. */
  more?: string
  holds?: boolean
}

function behavior(run: Run, attributes: string[], additive = ''): string {
  const node = `<p:cTn dur="${typeof run.ms === 'number' ? Math.max(1, Math.round(run.ms)) : run.ms}"${run.more ?? ''}${run.holds === false ? '' : ' fill="hold"'}`
  const start = run.at === undefined ? '/>' : `><p:stCondLst><p:cond delay="${Math.round(run.at)}"/></p:stCondLst></p:cTn>`
  const names = attributes.length ? `<p:attrNameLst>${attributes.map((a) => `<p:attrName>${a}</p:attrName>`).join('')}</p:attrNameLst>` : ''
  return `<p:cBhvr${additive}>${node}${start}<p:tgtEl><p:spTgt/></p:tgtEl>${names}</p:cBhvr>`
}

const value = (v: string) => (/^-?[\d.]+$/.test(v) ? `<p:fltVal val="${v}"/>` : `<p:strVal val="${v}"/>`)
const set = (run: Run, attribute: string, to: string) => `<p:set>${behavior(run, [attribute])}<p:to><p:strVal val="${to}"/></p:to></p:set>`
const filter = (name: string, run: Run, out = false) => `<p:animEffect transition="${out ? 'out' : 'in'}" filter="${name}">${behavior({ holds: false, ...run }, [])}</p:animEffect>`
const scale = (by: number, run: Run) => `<p:animScale>${behavior(run, [])}<p:by x="${by}" y="${by}"/></p:animScale>`
const squash = (y: number, run: Run) => `<p:animScale>${behavior(run, [])}<p:to x="100000" y="${y}"/></p:animScale>`
const turn = (degrees: number, run: Run) => `<p:animRot by="${Math.round(degrees * 60_000)}">${behavior(run, ['r'])}</p:animRot>`
const colored = (attribute: string, run: Run, to: string) => `<p:animClr clrSpc="rgb" dir="cw">${behavior(run, [attribute])}<p:to><a:srgbClr val="${to}"/></p:to></p:animClr>`
const shifted = (attribute: string, run: Run, [h, s, l]: [number, number, number]) => `<p:animClr clrSpc="hsl" dir="cw">${behavior(run, [attribute])}<p:by><p:hsl h="${h}" s="${s}" l="${l}"/></p:by></p:animClr>`

/** A number going from value to value, at these shares of its time. */
interface Going {
  attribute: string
  values: [number, string][]
  formula?: string
  /** The shares of the whole effect it starts at and takes. */
  at?: number
  for?: number
  /** Shares spent speeding up and slowing down. */
  speeds?: [number, number]
  warp?: string
}

const goes = (attribute: string, from: string, to: string, more: Partial<Going> = {}): Going => ({ attribute, values: [[0, from], [1, to]], ...more })

function anim(g: Going, ms: number): string {
  const [a, d] = g.speeds ?? [0, 0]
  const more = `${a ? ` accel="${a * 100_000}"` : ''}${d ? ` decel="${d * 100_000}"` : ''}${g.warp ? ` tmFilter="${g.warp}"` : ''}`
  const steps = g.values.map(([at, v], i) => `<p:tav tm="${Math.round(at * 100_000)}"${g.formula && !i ? ` fmla="${g.formula}"` : ''}><p:val>${value(v)}</p:val></p:tav>`)
  return `<p:anim calcmode="lin" valueType="num">${behavior({ ms: (g.for ?? 1) * ms, at: g.at === undefined ? undefined : g.at * ms, more }, [g.attribute])}<p:tavLst>${steps.join('')}</p:tavLst></p:anim>`
}

/** The same thing backwards, for the exit that undoes an entrance. */
function backwards(g: Going): Going {
  const now = (v: string) => v.replaceAll('#ppt', 'ppt')
  const at = g.at === undefined ? undefined : 1 - g.at - (g.for ?? 1)
  const values = g.values.map(([at, v]): [number, string] => [1 - at, now(v)]).reverse()
  // `ppt_y` is where it is when this starts, so what follows on goes from there.
  if (at && at > 0.001) values[0][1] = g.attribute
  return {
    ...g,
    values,
    formula: g.formula && now(g.formula),
    at,
    speeds: g.speeds && [g.speeds[1], g.speeds[0]],
  }
}

function effect(cls: EffectClass, preset: number, subtype: number, does: string, more = ''): string {
  return `<p:cTn ${NS} presetID="${preset}" presetClass="${cls}" presetSubtype="${subtype}"${more} fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>${does}</p:childTnLst></p:cTn>`
}

// ── Coming in and going out

const FROM: Record<string, string> = { 8: 'left', 2: 'right', 1: 'top', 4: 'bottom', 9: 'top left', 3: 'top right', 12: 'bottom left', 6: 'bottom right' }
const directions = (word: string, list: number[]): EffectKind['choices'] => ({ label: 'Direction', options: list.map((n) => ({ value: String(n), label: `${word} ${FROM[n]}` })) })
const options = (label: string, all: Record<string, string>, order: string[] = Object.keys(all)): EffectKind['choices'] => ({ label, options: order.map((v) => ({ value: v, label: all[v] })) })
const LINES = options('Direction', { 10: 'Horizontal', 5: 'Vertical' }, ['10', '5'])
const INWARD = options('Direction', { 16: 'In', 32: 'Out' }, ['32', '16'])
const SIDES = [4, 8, 2, 1]

/** An entrance, and the exit that's the same backwards. */
interface Both {
  preset: number
  names: [string, string]
  ms: number
  choices?: (out: boolean) => EffectKind['choices']
  /** What it moves, and the filter it shows through. An exit does it backwards. */
  does: (subtype: number, out: boolean) => { goes?: Going[]; filter?: string }
}

const same = (choices: EffectKind['choices']) => () => choices
const fromSides = (list: number[]) => (out: boolean) => directions(out ? 'To' : 'From', list)
const from = (n: number, [left, right, top, bottom]: string[]): Going[] => [
  goes('ppt_x', n & 8 ? left : n & 2 ? right : '#ppt_x', '#ppt_x'),
  goes('ppt_y', n & 1 ? top : n & 4 ? bottom : '#ppt_y', '#ppt_y'),
]
const OFF = ['0-#ppt_w/2', '1+#ppt_w/2', '0-#ppt_h/2', '1+#ppt_h/2']
const EDGE = ['#ppt_x-#ppt_w/2', '#ppt_x+#ppt_w/2', '#ppt_y-#ppt_h/2', '#ppt_y+#ppt_h/2']
const grows = (w: string, h = w.replaceAll('_w', '_h')) => [goes('ppt_w', w, '#ppt_w'), goes('ppt_h', h, '#ppt_h')]
const SPINS = '#ppt_w*sin(2.5*pi*$)'
const TURNS: Record<number, string> = { 9: 'upLeft', 3: 'upRight', 12: 'downLeft', 6: 'downRight' }
const WIPES: Record<number, string> = { 1: 'up', 4: 'down', 8: 'left', 2: 'right' }
// In, as an exit, is out as an entrance.
const ZOOMED: Record<number, string> = { 16: '0', 272: '2/3*#ppt_w', 32: '4*#ppt_w', 288: '4/3*#ppt_w' }
const ZOOMS: Record<string, string> = { 16: 'In', 272: 'In slightly', 32: 'Out', 288: 'Out slightly' }

const BOTH: Both[] = [
  { preset: 10, names: ['Fade', 'Fade'], ms: 500, does: () => ({ filter: 'fade' }) },
  { preset: 2, names: ['Fly in', 'Fly out'], ms: 500, choices: fromSides([4, 8, 2, 1, 12, 6, 9, 3]), does: (n) => ({ goes: from(n, OFF) }) },
  { preset: 42, names: ['Float up', 'Float down'], ms: 1000, does: () => ({ filter: 'fade', goes: [goes('ppt_x', '#ppt_x', '#ppt_x'), goes('ppt_y', '#ppt_y+.1', '#ppt_y')] }) },
  { preset: 47, names: ['Float down', 'Float up'], ms: 1000, does: () => ({ filter: 'fade', goes: [goes('ppt_x', '#ppt_x', '#ppt_x'), goes('ppt_y', '#ppt_y-.1', '#ppt_y')] }) },
  { preset: 22, names: ['Wipe', 'Wipe'], ms: 500, choices: () => directions('From', SIDES), does: (n) => ({ filter: `wipe(${WIPES[n]})` }) },
  { preset: 16, names: ['Split', 'Split'], ms: 500, choices: same(options('Direction', { 21: 'Vertical in', 37: 'Vertical out', 26: 'Horizontal in', 42: 'Horizontal out' })), does: (n) => ({ filter: `barn(${{ 21: 'inVertical', 26: 'inHorizontal', 37: 'outVertical', 42: 'outHorizontal' }[n]})` }) },
  { preset: 53, names: ['Zoom', 'Zoom'], ms: 500, does: () => ({ goes: grows('0', '0'), filter: 'fade' }) },
  { preset: 23, names: ['Basic zoom', 'Basic zoom'], ms: 500, choices: same(options('Direction', ZOOMS, ['16', '272', '32', '288'])), does: (n, out) => ({ goes: grows(ZOOMED[n + (out ? (n % 32 ? 16 : -16) : 0)]) }) },
  { preset: 31, names: ['Grow and turn', 'Shrink and turn'], ms: 1000, does: () => ({ goes: [...grows('0', '0'), goes('style.rotation', '90', '0')], filter: 'fade' }) },
  { preset: 45, names: ['Swivel', 'Swivel'], ms: 2000, does: () => ({ filter: 'fade', goes: [goes('ppt_w', '0', '1', { formula: SPINS }), goes('ppt_h', '#ppt_h', '#ppt_h')] }) },
  { preset: 37, names: ['Rise up', 'Sink down'], ms: 1000, does: () => ({ filter: 'fade', goes: [goes('ppt_x', '#ppt_x', '#ppt_x'), goes('ppt_y', '#ppt_y+1', '#ppt_y-.03', { at: 0, for: 0.9, speeds: [0, 1] }), goes('ppt_y', '#ppt_y-.03', '#ppt_y', { at: 0.9, for: 0.1, speeds: [1, 0] })] }) },
  { preset: 55, names: ['Expand', 'Contract'], ms: 1000, does: () => ({ goes: grows('#ppt_w*0.70', '#ppt_h'), filter: 'fade' }) },
  { preset: 17, names: ['Stretch', 'Collapse'], ms: 500, choices: (out) => ({ label: 'Direction', options: [{ value: '10', label: 'Across' }, ...directions(out ? 'To' : 'From', SIDES)!.options] }), does: (n) => ({ goes: n === 10 ? grows('0', '#ppt_h') : [...from(n, EDGE), ...(n & 10 ? grows('0', '#ppt_h') : grows('#ppt_w', '0'))] }) },
  { preset: 12, names: ['Peek in', 'Peek out'], ms: 500, choices: fromSides(SIDES), does: (n) => ({ filter: `slide(from${FROM[n][0].toUpperCase()}${FROM[n].slice(1)})` }) },
  { preset: 21, names: ['Wheel', 'Wheel'], ms: 2000, choices: same(options('Spokes', { 1: '1 spoke', 2: '2 spokes', 3: '3 spokes', 4: '4 spokes', 8: '8 spokes' })), does: (n) => ({ filter: `wheel(${n})` }) },
  { preset: 20, names: ['Wedge', 'Wedge'], ms: 2000, does: () => ({ filter: 'wedge' }) },
  { preset: 4, names: ['Box', 'Box'], ms: 2000, choices: same(INWARD), does: (n) => ({ filter: `box(${n === 16 ? 'in' : 'out'})` }) },
  { preset: 6, names: ['Circle', 'Circle'], ms: 2000, choices: same(INWARD), does: (n) => ({ filter: `circle(${n === 16 ? 'in' : 'out'})` }) },
  { preset: 8, names: ['Diamond', 'Diamond'], ms: 2000, choices: same(INWARD), does: (n) => ({ filter: `diamond(${n === 16 ? 'in' : 'out'})` }) },
  { preset: 13, names: ['Plus', 'Plus'], ms: 2000, choices: same(INWARD), does: (n) => ({ filter: `plus(${n === 16 ? 'in' : 'out'})` }) },
  { preset: 3, names: ['Blinds', 'Blinds'], ms: 500, choices: same(LINES), does: (n) => ({ filter: `blinds(${n === 5 ? 'vertical' : 'horizontal'})` }) },
  { preset: 14, names: ['Random bars', 'Random bars'], ms: 500, choices: same(LINES), does: (n) => ({ filter: `randombar(${n === 5 ? 'vertical' : 'horizontal'})` }) },
  { preset: 5, names: ['Checkerboard', 'Checkerboard'], ms: 500, choices: same(options('Direction', { 10: 'Across', 5: 'Down' }, ['10', '5'])), does: (n) => ({ filter: `checkerboard(${n === 5 ? 'down' : 'across'})` }) },
  { preset: 18, names: ['Strips', 'Strips'], ms: 500, choices: (out) => directions(out ? 'From' : 'To', [12, 6, 9, 3]), does: (n) => ({ filter: `strips(${TURNS[n]})` }) },
  { preset: 9, names: ['Dissolve in', 'Dissolve out'], ms: 500, does: () => ({ filter: 'dissolve' }) },
]

/** Falling in, lower with each bounce. */
function bounces(ms: number, out: boolean): string {
  const at = (v: number) => (v * ms) / 2000
  const squashes = [[out ? 620 : 650, 60_000], [1312, 80_000], [1642, 90_000], [1808, 95_000]]
    .map(([start, to]) => squash(to, { at: at(start), ms: at(26) }) + squash(100_000, { at: at(start + 26), ms: at(166), more: ' decel="50000"' }))
    .join('')
  const slow = '0,0; 0.125,0.2665; 0.25,0.4; 0.375,0.465; 0.5,0.5; 0.625,0.535; 0.75,0.6; 0.875,0.7335; 1,1'
  const falls: [number, number, number, string][] = [
    [0, 664, 3, '0.0,0.0; 0.25,0.07; 0.50,0.2; 0.75,0.467; 1.0,1.0'],
    [664, 664, 9, slow],
    [1324, 332, 27, slow],
    [1656, 164, 81, slow],
  ]
  const y = falls.map(([start, dur, part, warp], i) => goes('ppt_y', i ? '0' : '0.5', '1', { at: start / 2000, for: dur / 2000, warp, formula: `#ppt_y-sin(pi*$)/${part}` }))
  const x = goes('ppt_x', '#ppt_x-0.25', '#ppt_x', { at: 0, for: 0.911, warp: '0,0; 0.14,0.36; 0.43,0.73; 0.71,0.91; 1.0,1.0' })
  if (out) {
    // It leaves to the right, and drops at the end. `ppt_y` is where the fall before left it.
    const down = falls.map(([start, dur, part, warp], i) =>
      goes('ppt_y', '0', i ? '1' : '0.5', { at: start / 2000, for: dur / 2000, warp: i ? warp : undefined, formula: `ppt_y${i ? '-' : '+'}sin(pi*$)/${part}` }))
    const away = [goes('ppt_x', 'ppt_x', 'ppt_x+0.25', { at: 0, for: 0.911 }), ...down, goes('ppt_y', 'ppt_y', 'ppt_y+ppt_h', { at: 0.91, for: 0.09, speeds: [0.5, 0] })]
    return filter('wipe(down)', { at: at(1820), ms: at(180) }, true) + away.map((g) => anim(g, ms)).join('') + squashes
  }
  return (
    filter('wipe(down)', { at: 0, ms: at(580) }) +
    [x, ...y].map((g) => anim(g, ms)).join('') +
    squashes
  )
}

const shows = set({ at: 0, ms: 1 }, 'style.visibility', 'visible')
const hides = (ms: number) => set({ at: Math.max(0, Math.round(ms) - 1), ms: 1 }, 'style.visibility', 'hidden')

const entrances = BOTH.map((b): EffectKind => ({
  class: 'entr', preset: b.preset, label: b.names[0], ms: b.ms, choices: b.choices?.(false),
  make: ({ choice, ms }) => {
    const { goes = [], filter: name } = b.does(Number(choice), false)
    return effect('entr', b.preset, Number(choice), shows + goes.map((g) => anim(g, ms)).join('') + (name ? filter(name, { ms }) : ''))
  },
}))

const exits = BOTH.map((b): EffectKind => ({
  class: 'exit', preset: b.preset, label: b.names[1], ms: b.ms, choices: b.choices?.(true),
  make: ({ choice, ms }) => {
    const { goes = [], filter: name } = b.does(Number(choice), true)
    return effect('exit', b.preset, Number(choice), goes.map((g) => anim(backwards(g), ms)).join('') + (name ? filter(name, { ms }, true) : '') + hides(ms))
  },
}))

// ── In place

const COLORED = ['style.color', 'fillcolor', 'stroke.color']
const solid = (ms: number, more = '') => set({ ms, more }, 'fill.type', 'solid') + set({ ms, more }, 'fill.on', 'true')
const shift = (preset: number, label: string, by: [number, number, number]): EffectKind => ({
  class: 'emph', preset, label, ms: 500,
  make: ({ ms }) => effect('emph', preset, 0, COLORED.map((a) => shifted(a, { ms }, by)).join('') + set({ ms }, 'fill.type', 'solid')),
})

const emphases: EffectKind[] = [
  { class: 'emph', preset: 26, label: 'Pulse', ms: 500, make: ({ ms }) => effect('emph', 26, 0, filter('fade', { ms, more: ' tmFilter="0, 0; .2, .5; .8, .5; 1, 0"' }, true) + scale(105_000, { ms: ms / 2, more: ' autoRev="1"' })) },
  { class: 'emph', preset: 6, label: 'Grow or shrink', ms: 2000, amount: { label: 'Size', suffix: '%', min: 1, max: 1000, usual: 150 }, make: ({ amount, ms }) => effect('emph', 6, 0, scale(amount * 1000, { ms })) },
  { class: 'emph', preset: 8, label: 'Spin', ms: 2000, amount: { label: 'Turn', suffix: '°', min: -3600, max: 3600, usual: 360 }, make: ({ amount, ms }) => effect('emph', 8, 0, turn(amount, { ms })) },
  { class: 'emph', preset: 32, label: 'Teeter', ms: 1000, make: ({ ms }) => effect('emph', 32, 0, [2, -4, 4, -4, 2].map((by, i) => turn(by, { at: (i * ms) / 5, ms: ms / (i ? 5 : 10) })).join('')) },
  { class: 'emph', preset: 35, label: 'Blink', ms: 1000, make: ({ ms }) => effect('emph', 35, 0, `<p:anim calcmode="discrete" valueType="str">${behavior({ ms }, ['style.visibility'])}<p:tavLst><p:tav tm="0"><p:val><p:strVal val="hidden"/></p:val></p:tav><p:tav tm="50000"><p:val><p:strVal val="visible"/></p:val></p:tav></p:tavLst></p:anim>`) },
  {
    class: 'emph', preset: 9, label: 'Transparency', ms: 0, amount: { label: 'Transparency', suffix: '%', min: 0, max: 100, usual: 50 },
    make: ({ amount }) => {
      const left = String(Number((1 - amount / 100).toFixed(2)))
      return effect('emph', 9, 0, set({ ms: 'indefinite' }, 'style.opacity', left) + `<p:animEffect filter="image" prLst="opacity: ${left}">${behavior({ ms: 'indefinite', holds: false }, [])}</p:animEffect>`)
    },
  },
  { class: 'emph', preset: 1, label: 'Fill color', ms: 2000, color: true, make: ({ color, ms }) => effect('emph', 1, 2, colored('fillcolor', { ms }, color) + solid(ms)) },
  { class: 'emph', preset: 7, label: 'Line color', ms: 2000, color: true, make: ({ color, ms }) => effect('emph', 7, 2, colored('stroke.color', { ms }, color) + set({ ms }, 'stroke.on', 'true')) },
  { class: 'emph', preset: 3, label: 'Text color', ms: 2000, color: true, text: true, make: ({ color, ms }) => effect('emph', 3, 2, colored('style.color', { ms }, color)) },
  { class: 'emph', preset: 27, label: 'Color pulse', ms: 500, color: true, make: ({ color, ms }) => effect('emph', 27, 0, ['style.color', 'fillcolor'].map((a) => colored(a, { ms: ms / 2, more: ' autoRev="1"', holds: false }, color)).join('') + solid(ms / 2, ' autoRev="1"').replaceAll(' fill="hold"', '')) },
  shift(24, 'Darken', [0, -12_549, -25_098]),
  shift(30, 'Lighten', [0, 12_549, 25_098]),
  shift(25, 'Desaturate', [0, -70_588, 0]),
  shift(21, 'Complementary color', [7_200_000, 0, 0]),
  { class: 'emph', preset: 15, label: 'Bold', ms: 0, text: true, make: () => effect('emph', 15, 0, set({ ms: 'indefinite' }, 'style.fontWeight', 'bold')) },
  { class: 'emph', preset: 18, label: 'Underline', ms: 500, text: true, make: ({ ms }) => effect('emph', 18, 0, set({ ms }, 'style.textDecorationUnderline', 'true')) },
]

// ── Along a path

/** Each choice is one of PowerPoint's own presets. */
const path = (label: string, choices: Record<string, string>, name = 'Direction', order?: string[]): EffectKind => {
  const all = options(name, choices, order)!
  return {
    class: 'path', preset: Number(all.options[0].value), label, ms: 2000, choices: all.options.length > 1 ? all : undefined,
    make: ({ choice, ms, aspect }) => alongPath(Number(choice), shapedPath(Number(choice), aspect), ms),
  }
}

/** The path a shape follows, slowing down and speeding up as PowerPoint has it. */
export function alongPath(preset: number, d: string, ms: number): string {
  const motion = `<p:animMotion origin="layout" path="${d}" pathEditMode="relative">${behavior({ ms }, ['ppt_x', 'ppt_y'])}</p:animMotion>`
  return effect('path', preset, 0, motion, ' accel="50000" decel="50000"')
}

const paths: EffectKind[] = [
  path('Line', { 42: 'Down', 64: 'Up', 35: 'Left', 63: 'Right', 49: 'Down and right', 56: 'Up and right' }, 'Direction', ['63', '35', '64', '42', '56', '49']),
  path('Arc', { 37: 'Down', 44: 'Up', 51: 'Left', 58: 'Right' }),
  path('Turn', { 50: 'Down', 36: 'Down and right', 43: 'Up', 57: 'Up and right' }, 'Direction', ['50', '36', '43', '57']),
  path('Shape', { 1: 'Circle', 7: 'Square', 13: 'Triangle', 3: 'Diamond', 15: 'Pentagon', 4: 'Hexagon', 10: 'Octagon', 14: 'Parallelogram', 8: 'Trapezoid', 9: 'Heart', 18: 'Teardrop', 32: 'Plus', 16: '4-point star', 5: '5-point star', 11: '6-point star', 17: '8-point star' }, 'Shape', ['1', '7', '13', '3', '15', '4', '10', '14', '8', '9', '18', '32', '16', '5', '11', '17']),
  path('Loop', { 26: 'Horizontal figure 8', 22: 'Vertical figure 8', 24: 'Loop the loop' }, 'Loop', ['26', '22', '24']),
  path('Wave', { 40: 'Sine wave', 38: 'Zigzag', 62: 'Stairs down' }, 'Wave', ['40', '38', '62']),
]

export const EFFECTS: readonly EffectKind[] = [
  { class: 'entr', preset: 1, label: 'Appear', ms: 0, make: () => effect('entr', 1, 0, shows) },
  ...entrances,
  { class: 'entr', preset: 26, label: 'Bounce', ms: 2000, make: ({ ms }) => effect('entr', 26, 0, shows + bounces(ms, false)) },
  ...emphases,
  { class: 'exit', preset: 1, label: 'Disappear', ms: 0, make: () => effect('exit', 1, 0, hides(1)) },
  ...exits,
  { class: 'exit', preset: 26, label: 'Bounce', ms: 2000, make: ({ ms }) => effect('exit', 26, 0, bounces(ms, true) + hides(ms)) },
  ...paths,
]

/** PowerPoint's names for others, which it writes and Writan plays. */
const OTHERS: Record<EffectClass, Record<number, string>> = {
  entr: { 7: 'Crawl in', 11: 'Flash once', 15: 'Spiral in', 19: 'Basic swivel', 24: 'Random effect', 25: 'Boomerang', 28: 'Credits', 29: 'Ease in', 30: 'Float', 35: 'Pinwheel', 41: 'Whip', 43: 'Center revolve', 48: 'Sling', 49: 'Spinner', 50: 'Compress', 51: 'Magnify', 52: 'Curve up', 54: 'Glide', 56: 'Flip', 58: 'Fold' },
  exit: { 7: 'Crawl out', 11: 'Flash once', 15: 'Spiral out', 19: 'Basic swivel', 24: 'Random effect', 25: 'Boomerang', 28: 'Credits', 29: 'Ease out', 30: 'Float', 35: 'Pinwheel', 41: 'Whip', 43: 'Center revolve', 48: 'Sling', 49: 'Spinner', 50: 'Compress', 51: 'Magnify', 52: 'Curve down', 54: 'Glide', 56: 'Flip', 58: 'Fold' },
  emph: { 2: 'Font', 4: 'Font size', 5: 'Font style', 10: 'Bold flash', 14: 'Blast', 16: 'Brush color', 19: 'Object color', 20: 'Text color by letter', 22: 'Complementary color 2', 23: 'Contrasting color', 28: 'Grow with color', 31: 'Style emphasis', 33: 'Vertical highlight', 34: 'Wave', 36: 'Shimmer' },
  path: { 0: 'Custom path' },
}

export const kindsOf = (cls: string) => EFFECTS.filter((k) => k.class === cls)

/** The kind an effect is, when it's one that can be added here. */
export function kindOf(e: Pick<SlideEffect, 'class' | 'preset'>): EffectKind | undefined {
  return EFFECTS.find((k) => k.class === e.class && (k.preset === e.preset || (k.class === 'path' && k.choices?.options.some((o) => o.value === String(e.preset)))))
}

export function effectLabel(e: Pick<SlideEffect, 'class' | 'preset'>): string {
  const kind = kindOf(e)
  // Which way a line goes, or what shape it is.
  const way = kind?.class === 'path' && kind.choices?.options.find((o) => o.value === String(e.preset))?.label
  if (way) return kind.choices!.label === 'Direction' ? `${kind.label} ${way.toLowerCase()}` : way
  return kind?.label ?? OTHERS[e.class as EffectClass]?.[e.preset] ?? CLASSES.find((c) => c.value === e.class)?.label ?? 'Animation'
}

/** Which of its kind's choices an effect has. */
export const choiceOf = (e: Pick<SlideEffect, 'class' | 'preset' | 'subtype'>) => String(e.class === 'path' ? e.preset : e.subtype)

/** How much an effect does, in its kind's unit. */
export function amountOf(e: SlideEffect): number | null {
  for (const b of readEffect(e.markup).behaviors) {
    if (b.does === 'scale') return Math.round((b.by ?? b.to ?? [1])[0] * 1000) / 10
    if (b.does === 'turn') return b.by ?? b.to
    if (b.does === 'set' && b.attribute === 'style.opacity') return Math.round((1 - Number(b.to)) * 100)
  }
  return null
}

/** The color an effect changes something to, as `RRGGBB`. */
export function colorOf(e: SlideEffect, palette: Palette): string | null {
  const b = readEffect(e.markup).behaviors.find((b) => b.does === 'color')
  return b?.does === 'color' && b.to ? hexOf(b.to, palette) : null
}

/** What a kind writes, with what isn't said as it usually is. */
export function markupOf(kind: EffectKind, look: Look = {}): string {
  const known = kind.choices?.options.some((o) => o.value === look.choice)
  return kind.make({
    choice: known ? look.choice! : (kind.choices?.options[0].value ?? (kind.class === 'path' ? String(kind.preset) : '0')),
    amount: look.amount ?? kind.amount?.usual ?? 0,
    color: look.color ?? 'FFC000',
    ms: Math.max(1, look.ms ?? kind.ms),
    aspect: look.aspect ?? 16 / 9,
  })
}
