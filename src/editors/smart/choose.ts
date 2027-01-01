// Which blocks the smart sidebar shows: how likely each is to be used next, and which of those fit together.

import type { TabbedSidebarKind } from '../../state/settings'

/** What the person is on: the kind of thing selected, where it is, and the paragraph, slide or cell there. No text and no counts. */
export interface Moment {
  sel: string
  in: string
  para: string
}

/** The model's names for what a moment can be, in the order it was trained on. */
const SEEN: Record<TabbedSidebarKind, [sel: readonly string[], place: readonly string[], para: readonly string[]]> = {
  docx: [
    ['caret', 'text', 'image', 'shape', 'equation', 'cells'],
    ['body', 'table', 'header', 'footer', 'footnote', 'textbox'],
    ['empty', 'title', 'heading', 'body', 'list', 'caption', 'toc', 'quote'],
  ],
  pptx: [
    ['none', 'slides', 'text', 'caret', 'shape', 'image', 'table', 'cells', 'chart', 'line', 'video', 'equation', 'several'],
    ['none', 'title', 'body', 'textbox', 'shape', 'table'],
    ['title', 'content', 'two', 'section', 'blank', 'other'],
  ],
  xlsx: [
    ['cell', 'range', 'row', 'column', 'all'],
    ['none', 'table', 'pivot', 'sparkline', 'filtered'],
    ['empty', 'header', 'text', 'number', 'date', 'formula', 'link'],
  ],
}

/** The blocks the model knows, in its order, with the ids they have here. */
export const KNOWN: Record<TabbedSidebarKind, readonly (readonly [name: string, ...ids: string[]])[]> = {
  docx: [['text', 'text'], ['text-more', 'text-more'], ['image', 'image'], ['effects', 'effects'], ['alt', 'alt-text', 'alt-shape', 'alt-table'], ['paragraph', 'paragraph'], ['spacing', 'spacing'], ['header-footer', 'header-footer'], ['equation', 'equation'], ['table', 'table'], ['table-more', 'table-more'], ['insert', 'insert'], ['comments', 'comments'], ['page', 'page'], ['review', 'restriction'], ['references', 'references'], ['check', 'check']],
  pptx: [['insert', 'insert'], ['equation', 'equation'], ['chart', 'chart'], ['table', 'table'], ['cells', 'cells'], ['text', 'text'], ['text-more', 'text-more'], ['fill', 'fill'], ['effects', 'effects'], ['object', 'object'], ['link', 'link'], ['alt', 'alt-text', 'alt-shape'], ['slide', 'slide'], ['footers', 'footers'], ['transition', 'transition'], ['animations', 'animations'], ['comments', 'comments'], ['design', 'design'], ['theme', 'theme'], ['size', 'size'], ['check', 'check'], ['present', 'present']],
  xlsx: [['pivot', 'pivot'], ['sparklines', 'sparklines'], ['cells', 'cells'], ['link', 'link'], ['comments', 'comments'], ['rows-columns', 'rows-columns'], ['data', 'sort-filter'], ['table-more', 'table-more'], ['insert', 'chart'], ['encoding', 'encoding'], ['conditional', 'conditional'], ['validation', 'validation'], ['sheet', 'sheet'], ['page-setup', 'page-setup'], ['print-more', 'print-more'], ['check', 'check']],
}

/** The model's number for the block with an id, or -1 for one it doesn't know. */
export const known = (kind: TabbedSidebarKind, id: string) => KNOWN[kind].findIndex(([, ...ids]) => ids.includes(id))

/** What can happen between one choice and the next, besides a command, in the order the model was trained on. */
export const EVENTS = ['type', 'delete', 'undo', 'paste', 'copy', 'go', 'scroll', 'file'] as const
export type Happened = (typeof EVENTS)[number] | { block: number; /** With a button here, not a shortcut. */ here: boolean }
/** Where somebody was, what they'd just done, and whether they'd just got there. */
export interface Step {
  moment: Moment
  after: Happened | null
  fresh: boolean
}
/** How many steps back the model was trained to look. */
export const STEPS = 80

/** What the network reads for one step. Must match how the model was trained. */
export function features(kind: TabbedSidebarKind, { moment: m, after, fresh }: Step): number[] {
  const [sel, place, para] = SEEN[kind]
  const command = after && typeof after === 'object' ? after : null
  return [
    ...sel.map((v) => Number(v === m.sel)),
    ...place.map((v) => Number(v === m.in)),
    ...para.map((v) => Number(v === m.para)),
    ...KNOWN[kind].map((_, i) => Number(i === command?.block)),
    ...EVENTS.map((e) => Number(e === after)),
    Number(!!command?.here),
    Number(!!command && !command.here),
    Number(fresh),
  ]
}

/** One layer: `scale` times 8-bit `weights`, a row for each output. */
interface Layer {
  inputs: number
  scale: Float32Array
  bias: Float32Array
  weights: Int8Array
}
/** A small recurrent network: what goes into its memory, the memory's own part, and two layers that read both. */
export type Net = [input: Layer, memory: Layer, hidden: Layer, out: Layer]

/** The three networks in `model.bin`: for each, four layers of a size, then their scales, biases and weights. */
export function readNets(bytes: ArrayBuffer): Record<TabbedSidebarKind, Net> {
  const view = new DataView(bytes)
  let at = 0
  const layer = (): Layer => {
    const inputs = view.getUint16(at, true)
    const outputs = view.getUint16(at + 2, true)
    at += 4
    const floats = () => {
      const out = new Float32Array(outputs)
      for (let i = 0; i < outputs; i++, at += 4) out[i] = view.getFloat32(at, true)
      return out
    }
    const scale = floats()
    const bias = floats()
    const weights = new Int8Array(bytes.slice(at, at + inputs * outputs))
    at += inputs * outputs
    return { inputs, scale, bias, weights }
  }
  const net = (): Net => [layer(), layer(), layer(), layer()]
  return { docx: net(), pptx: net(), xlsx: net() }
}

function through({ inputs, scale, bias, weights }: Layer, x: ArrayLike<number>): Float32Array {
  const out = new Float32Array(scale.length)
  for (let o = 0; o < out.length; o++) {
    let sum = 0
    for (let i = 0; i < inputs; i++) sum += weights[o * inputs + i] * x[i]
    out[o] = sum * scale[o] + bias[o]
  }
  return out
}

const gate = (v: number) => 1 / (1 + Math.exp(-v))

/** How likely each block the model knows is to be the next one used, of those in `here`, after these steps, the last of which is now. */
export function likely(net: Net, kind: TabbedSidebarKind, steps: readonly Step[], here: readonly number[]): Map<number, number> {
  const [input, memory, hidden, out] = net
  const w = memory.inputs
  let h = new Float32Array(w)
  let x: number[] = []
  for (const step of steps.slice(-STEPS)) {
    x = features(kind, step)
    const a = through(input, x)
    const b = through(memory, h)
    // A gated recurrent unit, laid out as PyTorch has it: reset, update, new.
    h = h.map((old, i) => {
      const keep = gate(a[w + i] + b[w + i])
      return (1 - keep) * Math.tanh(a[2 * w + i] + gate(a[i] + b[i]) * b[2 * w + i]) + keep * old
    })
  }
  const c = through(out, through(hidden, [...x, ...h]).map((v) => Math.max(0, v)))
  const top = Math.max(...here.map((i) => c[i]))
  const e = here.map((i) => Math.exp(c[i] - top))
  const sum = e.reduce((n, v) => n + v, 0)
  return new Map(here.map((i, k) => [i, e[k] / sum]))
}

/** The blocks that fit in `room` together and are the likeliest to have what's needed next between them. */
export function fitting(blocks: readonly { id: string; height: number; worth: number }[], room: number): Set<string> {
  const unit = 4
  const n = Math.max(0, Math.floor(room / unit))
  let best = new Float64Array(n + 1)
  const took: Uint8Array[] = []
  const sizes = blocks.map((b) => Math.ceil(b.height / unit))
  blocks.forEach((b, i) => {
    const next = best.slice()
    const t = new Uint8Array(n + 1)
    for (let r = sizes[i]; r <= n; r++) {
      const v = best[r - sizes[i]] + b.worth + 1e-6
      if (v > best[r]) {
        next[r] = v
        t[r] = 1
      }
    }
    best = next
    took.push(t)
  })
  const out = new Set<string>()
  for (let i = blocks.length - 1, r = n; i >= 0; i--) {
    if (!took[i][r]) continue
    out.add(blocks[i].id)
    r -= sizes[i]
  }
  return out
}
