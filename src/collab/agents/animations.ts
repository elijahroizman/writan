// A slide's animations for agents: as read_document lists them, and animate_slide.

import { alongPath, amountOf, choiceOf, CLASSES, colorOf, effectLabel, kindOf, kindsOf, markupOf, type EffectKind } from '../../editors/pptx/animations/catalog'
import { readPath, writePath } from '../../editors/pptx/animations/motionPath'
import { themed } from '../../editors/pptx/animations/colors'
import { rowsOf, type Row } from '../../editors/pptx/animations/rows'
import { isWave, soundsIn } from '../../editors/pptx/animations/sounds'
import type { AfterAnimation, AnimationBuild, AnimationOp, AnimationSound, EffectPlace, SlidesEngine } from '../../engine/slides/engine'
import { type Answer, type Args, bool, doc, grouped, hexColor, int, need, num, str, type Tool, ToolError, whileOpen } from './common'
import { pictureBytes } from './pictures'

const TYPES: Record<string, string> = { entrance: 'entr', emphasis: 'emph', exit: 'exit', 'motion path': 'path' }
const STARTS = { 'on click': 'click', 'with previous': 'with', 'after previous': 'after' } as const
const BUILDS: Record<string, AnimationBuild> = { whole: 'whole', series: 'series', category: 'category', 'points by series': 'seriesPoints', 'points by category': 'categoryPoints', 'one by one': 'each', level: 'level' }
const AFTERWARDS: Record<string, AfterAnimation['do']> = { nothing: 'none', dim: 'dim', hide: 'hide', 'hide on next click': 'hideNext' }
const named = <T,>(names: Record<string, T>, value: T | undefined) => Object.keys(names).find((n) => names[n] === value)

export const ANIMATE_SLIDE: Tool = {
  name: 'animate_slide',
  description: 'PowerPoint: animates a shape in the slideshow, or changes, reorders or deletes an animation. read_document lists them, in the order they play. A wrong effect or option answers with those there are.',
  inputSchema: {
    type: 'object',
    properties: {
      document: doc,
      slide: { type: 'integer', description: 'From 1.' },
      action: { type: 'string', enum: ['add', 'change', 'delete'], description: 'Default add.' },
      animation: { type: 'integer', description: 'Its number on the slide, from 1. Not for add.' },
      shape: { type: 'string', description: 'For add: the shape’s id, like "4".' },
      type: { type: 'string', enum: Object.keys(TYPES), description: 'Default entrance.' },
      effect: { type: 'string', description: 'Like "Fade", "Fly in", "Pulse", "Spin", "Line". Default for a new one: Fade, Pulse, Fade or Line.' },
      option: { type: 'string', description: 'The effect’s direction or shape, like "From left" or "Circle".' },
      amount: { type: 'number', description: 'Percent for Grow or shrink and Transparency, degrees for Spin.' },
      color: { type: 'string', description: 'For a color effect, like "#1F4E79".' },
      path: { type: 'string', description: 'A motion path of its own, from where the shape is, in shares of the slide: "M 0 0 L 0.25 0 C 0.3 0 0.3 0.1 0.25 0.1".' },
      start: { type: 'string', enum: Object.keys(STARTS), description: 'Default for a new one: on click.' },
      trigger: { type: 'string', description: 'A shape whose click starts it, or "none".' },
      duration: { type: 'number', description: 'Seconds.' },
      delay: { type: 'number', description: 'Seconds after it would start.' },
      repeat: { type: 'number', description: 'How many times it plays, 0 for until the next click.' },
      text: { type: 'string', enum: ['whole', 'words', 'letters'], description: 'Plays the text whole, or a word or letter at a time.' },
      by_paragraph: { type: 'boolean', description: 'One paragraph of the shape’s text at a time.' },
      build: { type: 'string', enum: Object.keys(BUILDS), description: 'How a chart (series, category, points) or SmartArt diagram (one by one, level) comes in.' },
      afterwards: { type: 'string', enum: Object.keys(AFTERWARDS), description: 'What becomes of the shape once it has played. dim changes its color with the next click.' },
      dim_color: { type: 'string', description: 'For dim. Default "#A6A6A6".' },
      sound: { type: 'string', description: 'A WAV file’s path or address, the name of a sound the presentation has, "none", or "stop" to stop the one before.' },
      sound_data: { type: 'string', description: 'A WAV file as base64. sound is then its name.' },
      to: { type: 'integer', description: 'Its new number, among those the same clicks start.' },
    },
    required: ['document', 'slide'],
  },
}

const seconds = (ms: number) => `${Number((ms / 1000).toFixed(2))} s`

function describe(row: Row, n: number, e: SlidesEngine): string {
  const { effect, trigger, click } = row
  const kind = kindOf(effect)
  const option = effect.class !== 'path' && kind?.choices?.options.find((o) => o.value === choiceOf(effect))?.label
  const amount = kind?.amount && amountOf(effect)
  const color = kind?.color && colorOf(effect, e.theme)
  const does = [effectLabel(effect), option && option.toLowerCase(), amount != null && kind?.amount && `${amount}${kind.amount.suffix}`, color && `#${color}`].filter(Boolean).join(' ')
  const type = Object.keys(TYPES).find((t) => TYPES[t] === effect.class) ?? 'other'
  const start = trigger && effect.start === 'click' ? `on a click on "${trigger}"` : click ? `on click ${click}` : `${effect.start} the previous`
  return [
    `animation ${n + 1}: ${type} ${does} on shape "${effect.frame ?? '?'}"${effect.paragraphs ? ' by paragraph' : ''}${row.build ? ` by ${named(BUILDS, row.build)}`.replace('by one by', 'one by') : ''}${effect.pieces ? ` ${effect.pieces} one after another` : ''}, ${start}`,
    `takes ${seconds(effect.durationMs)}`,
    effect.delayMs && `after ${seconds(effect.delayMs)}`,
    effect.repeat !== 1 && (effect.repeat ? `${effect.repeat} times` : 'until the next click'),
    effect.after?.do === 'dim' ? `dims to #${themed(effect.after.color, e.theme) ?? effect.after.color} on the next click` : effect.after && effect.after.do !== 'none' && (effect.after.do === 'hide' ? 'then hides' : 'hides on the next click'),
    effect.sound?.do === 'play' ? `sound "${effect.sound.name}"` : effect.sound?.do === 'stop' && 'stops the sound before',
    effect.path && `path ${effect.path.length > 200 ? `${effect.path.slice(0, 200)}…` : effect.path}`,
  ].filter(Boolean).join(', ')
}

export const animationLines = (e: SlidesEngine, i: number): string[] => (e.slides[i]?.animated ? rowsOf(e.animations(i)).map((row, n) => `  - ${describe(row, n, e)}`) : [])

const plain = (s: string) => s.toLowerCase().replace(/[^a-z0-9]/g, '')

function wantedKind(cls: string, name: string): { kind: EffectKind; option?: string } {
  const kinds = kindsOf(cls)
  const kind = kinds.find((k) => plain(k.label) === plain(name))
  if (kind) return { kind }
  // "Circle" for the shape of a path, "Line right".
  for (const k of kinds) {
    const o = k.choices?.options.find((o) => plain(o.label) === plain(name) || plain(k.label + o.label) === plain(name))
    if (o) return { kind: k, option: o.value }
  }
  const type = CLASSES.find((c) => c.value === cls)!.label.toLowerCase()
  throw new ToolError(`There’s no ${type} “${name}”. There are: ${kinds.map((k) => k.label).join(', ')}.`)
}

/** What an effect is to look like, or undefined when nothing about that was given. */
function markupFrom(e: SlidesEngine, args: Args, row: Row | undefined): string | undefined {
  const [type, name, option, color, path] = ['type', 'effect', 'option', 'color', 'path'].map((k) => str(args, k))
  const amount = num(args, 'amount')
  if (row && [type, name, option, color, path, amount].every((v) => v === undefined)) return undefined
  if (type !== undefined && !TYPES[type]) throw new ToolError(`type is ${Object.keys(TYPES).join(', ')}.`)
  const was = row?.effect
  const cls = type ? TYPES[type] : path !== undefined ? 'path' : (was?.class ?? 'entr')
  const ms = was?.durationMs || undefined
  if (path !== undefined) {
    const read = readPath(path)
    if (cls !== 'path' || !read.legs.length || [read.from, ...read.legs.map((l) => l.to)].flat().some((v) => !Number.isFinite(v))) throw new ToolError('path goes with a motion path, and is like "M 0 0 L 0.25 0".')
    return alongPath(0, writePath(read), ms ?? 2000)
  }
  const now = was && was.class === cls ? kindOf(was) : undefined
  if (row && !now && name === undefined && type === undefined) throw new ToolError(`Give the effect: ${effectLabel(was!)} can’t be changed, only replaced.`)
  const wanted = name === undefined ? { kind: now ?? kindsOf(cls).find((k) => k.label === { entr: 'Fade', emph: 'Pulse', exit: 'Fade', path: 'Line' }[cls])!, option: undefined } : wantedKind(cls, name)
  const { kind } = wanted
  const same = kind === now
  let choice = wanted.option ?? (same && was ? choiceOf(was) : undefined)
  if (option !== undefined) {
    const hit = kind.choices?.options.find((o) => plain(o.label) === plain(option)) ?? kind.choices?.options.find((o) => plain(o.label).includes(plain(option)))
    if (!hit) throw new ToolError(kind.choices ? `${kind.label} has these options: ${kind.choices.options.map((o) => o.label).join(', ')}.` : `${kind.label} has no options.`)
    choice = hit.value
  }
  if (amount !== undefined && (!kind.amount || amount < kind.amount.min || amount > kind.amount.max)) throw new ToolError(kind.amount ? `amount is ${kind.amount.min} to ${kind.amount.max}.` : `${kind.label} has no amount.`)
  if (color !== undefined && !kind.color) throw new ToolError(`${kind.label} has no color.`)
  return markupOf(kind, {
    choice,
    amount: amount ?? (same && was ? (amountOf(was) ?? undefined) : undefined),
    color: color !== undefined ? hexColor(color, 'color').replace('#', '').toUpperCase() : was ? (colorOf(was, e.theme) ?? undefined) : undefined,
    ms: same ? ms : undefined,
    aspect: e.width / e.height,
  })
}

function afterFrom(args: Args, row: Row | undefined): AfterAnimation | undefined {
  const [name, color] = [str(args, 'afterwards'), str(args, 'dim_color')]
  if (name !== undefined && !Object.hasOwn(AFTERWARDS, name)) throw new ToolError(`afterwards is ${Object.keys(AFTERWARDS).join(', ')}.`)
  const was = row?.effect.after
  const now = name === undefined ? (color === undefined ? undefined : (was?.do ?? 'none')) : AFTERWARDS[name]
  if (color !== undefined && now !== 'dim') throw new ToolError('dim_color goes with afterwards: dim.')
  if (now === undefined) return undefined
  if (now !== 'dim') return { do: now }
  return { do: 'dim', color: color === undefined ? (was?.do === 'dim' ? was.color : 'A6A6A6') : hexColor(color, 'dim_color').replace('#', '').toUpperCase() }
}

/** The sound asked for. One from a file isn't in the presentation yet: `bytes` are to be added to it. */
async function soundFrom(e: SlidesEngine, args: Args, local: boolean): Promise<{ sound: AnimationSound; bytes?: Uint8Array } | undefined> {
  const [name, data] = [str(args, 'sound'), str(args, 'sound_data')]
  if (data === undefined) {
    if (name === undefined) return undefined
    if (name === 'none' || name === 'stop') return { sound: { do: name } }
    const there = soundsIn(e)
    const same = there.find((s) => plain(s.name.replace(/\.wav$/i, '')) === plain(name.replace(/\.wav$/i, '')))
    if (same) return { sound: same }
    if (!/[\\/]/.test(name)) throw new ToolError(`The presentation has no sound “${name}”. ${there.length ? `It has: ${there.map((s) => s.name).join(', ')}. ` : ''}Give a WAV file’s path or address${local ? '' : ' as sound_data'}.`)
  }
  const file = await whileOpen(e, pictureBytes(data !== undefined ? { data } : /^https?:/i.test(name!) ? { url: name } : { path: name }, local, 'sound'))
  if (!isWave(file.bytes)) throw new ToolError('That isn’t a WAV file, the only kind PowerPoint plays with animations.')
  return { sound: { do: 'play', media: '', name: data !== undefined ? (name ?? 'Sound.wav') : file.name }, bytes: file.bytes }
}

export async function animateSlide(e: SlidesEngine, i: number, args: Args, local: boolean): Promise<Answer> {
  const action = str(args, 'action') ?? 'add'
  if (!['add', 'change', 'delete'].includes(action)) throw new ToolError('action is add, change or delete.')
  const rows = () => rowsOf(e.animations(i))
  const lines = () => animationLines(e, i).join('\n')
  const after = () => (lines() ? `\nThe slide’s animations now:\n${lines()}` : '\nThe slide has no animations now.')
  let row: Row | undefined
  if (action !== 'add') {
    row = rows()[(int(args, 'animation') ?? 0) - 1]
    if (!row) throw new ToolError(rows().length ? `Give animation, 1 to ${rows().length}:\n${lines()}` : `Slide ${i + 1} has no animations.`)
  }
  const shapeId = (key: string, id: string): number => {
    const elements = JSON.parse(e.doc.elements(i)) as { id: string }[]
    if (!elements.some((el) => el.id === id)) throw new ToolError(`Slide ${i + 1} has no shape "${id}" for ${key}, or it’s inside a group, which animates as one. read_document lists them.`)
    return Number(id)
  }
  // Everything is looked at before anything changes.
  const markup = action === 'delete' ? undefined : markupFrom(e, args, row)
  const startName = str(args, 'start')
  if (startName !== undefined && !(startName in STARTS)) throw new ToolError(`start is ${Object.keys(STARTS).join(', ')}.`)
  const start = startName === undefined ? undefined : STARTS[startName as keyof typeof STARTS]
  const on = str(args, 'trigger')
  const trigger = on === undefined ? undefined : on === 'none' ? null : shapeId('trigger', on)
  const [duration, delay, repeat] = [num(args, 'duration'), num(args, 'delay'), num(args, 'repeat')]
  if (duration !== undefined && !(duration > 0 && duration <= 600)) throw new ToolError('duration is up to 600 seconds, and over 0.')
  if (delay !== undefined && !(delay >= 0 && delay <= 600)) throw new ToolError('delay is 0 to 600 seconds.')
  if (repeat !== undefined && !(repeat >= 0 && repeat <= 1000)) throw new ToolError('repeat is 0 to 1000.')
  const pieces = str(args, 'text') as 'whole' | 'words' | 'letters' | undefined
  if (pieces !== undefined && !['whole', 'words', 'letters'].includes(pieces)) throw new ToolError('text is whole, words or letters.')
  const each = bool(args, 'by_paragraph')
  if (row && each !== undefined && each !== !!row.effect.paragraphs) shapeId('by_paragraph', row.effect.frame ?? '')
  const buildName = str(args, 'build')
  if (buildName !== undefined && !Object.hasOwn(BUILDS, buildName)) throw new ToolError(`build is ${Object.keys(BUILDS).join(', ')}.`)
  const build = buildName === undefined ? undefined : BUILDS[buildName]
  const afterwards = afterFrom(args, row)
  const to = int(args, 'to')
  const frame = action === 'add' ? shapeId('shape', need(str(args, 'shape'), 'the shape')) : 0

  const heard = action === 'delete' ? undefined : await soundFrom(e, args, local)
  // Someone may have changed the list while the sound came.
  if (row && JSON.stringify(rows()[(int(args, 'animation') ?? 0) - 1]) !== JSON.stringify(row)) throw new ToolError(`The slide’s animations changed meanwhile. They are now:\n${lines()}`)

  let places: EffectPlace[] = row?.places ?? []
  const run = (op: AnimationOp) => {
    const { places: now, error } = e.animate(i, op)
    if (error) throw new ToolError(error)
    places = now ?? []
  }
  if (action === 'delete') {
    run({ do: 'remove', on: places })
    return { text: 'Deleted the animation.', after }
  }
  grouped(e, () => {
    if (action === 'add') run({ do: 'add', frame, markup: markup!, start: start ?? 'click', paragraphs: each, ...(trigger ? { trigger } : {}) })
    else {
      if (markup) run({ do: 'replace', on: places, markup })
      if (each !== undefined && each !== !!row!.effect.paragraphs) run({ do: 'paragraphs', on: places, each })
      if (trigger !== undefined && trigger !== (row!.trigger ? Number(row!.trigger) : null)) run({ do: 'trigger', on: places, trigger })
    }
    if (build && build !== (row?.build ?? 'whole')) run({ do: 'build', on: places, by: build })
    const sound = heard?.bytes && heard.sound.do === 'play' ? { ...heard.sound, media: e.doc.addSound(heard.bytes) } : heard?.sound
    if (afterwards || sound || duration !== undefined || delay !== undefined || repeat !== undefined || start !== undefined || pieces !== undefined)
      run({ do: 'set', on: places, start, durationMs: duration && Math.round(duration * 1000), delayMs: delay === undefined ? undefined : Math.round(delay * 1000), repeat, pieces, after: afterwards, sound })
    if (to !== undefined) {
      const all = rows()
      const at = all.findIndex((r) => r.places[0].join() === places[0]?.join())
      const list = all.filter((r) => r.places[0][0] === places[0][0])
      // As far as it goes among those the same clicks start.
      const first = all.indexOf(list[0])
      const rest = list.filter((r) => r !== all[at])
      run({ do: 'move', on: places, to: rest.slice(0, Math.max(0, to - 1 - first)).reduce((n, r) => n + r.places.length, 0) })
    }
  })
  return { text: action === 'add' ? 'Added the animation.' : 'Done.', after }
}
