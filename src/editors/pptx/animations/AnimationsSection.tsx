import { ArrowDown, ArrowLeftRight, ArrowUp, Clock, LogIn, LogOut, Music, Play, Plus, Sparkles, Spline, Trash2 } from 'lucide-react'
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ColorField, Hint, IconButton, LinkButton, NumberField, PopoverMenu, Section, SelectField, Switch } from '../../../components/ui'
import { useEngineSelector } from '../../../engine/selector'
import type { AfterAnimation, AnimationBuild, AnimationOp, AnimationSequence, AnimationSound, EffectPlace, Element, SlideEffect, SlidesEngine } from '../../../engine/slides/engine'
import { pickSound, showError } from '../../../lib/platform'
import { Act, ActGrid, BlockRow, Tools } from '../../blocks'
import { alongPath, amountOf, CLASSES, choiceOf, colorOf, effectLabel, kindOf, kindsOf, markupOf, type EffectClass, type EffectKind } from './catalog'
import { themed } from './colors'
import { reversedPath } from './motionPath'
import { readPath, writePath } from '../../../engine/freeform/path'
import { pickedRow, placesAfter, rowsOf, type AnimatingProps, type Row } from './rows'
import { isWave, soundsIn } from './sounds'

const ICONS: Record<EffectClass, typeof LogIn> = { entr: LogIn, emph: Sparkles, exit: LogOut, path: Spline }
/** What a new one of each class is. */
const USUAL: Record<EffectClass, number> = { entr: 10, emph: 26, exit: 10, path: 63 }
const REPEATS: Record<string, string> = { 1: 'Once', 2: '2 times', 3: '3 times', 4: '4 times', 5: '5 times', 10: '10 times', 0: 'Until next click' }
const CUSTOM = 'custom'
const CHART_BUILDS: { value: AnimationBuild; label: string }[] = [
  { value: 'whole', label: 'All at once' },
  { value: 'series', label: 'By series' },
  { value: 'category', label: 'By category' },
  { value: 'seriesPoints', label: 'By point in series' },
  { value: 'categoryPoints', label: 'By point in category' },
]
const DIAGRAM_BUILDS: { value: AnimationBuild; label: string }[] = [
  { value: 'whole', label: 'All at once' },
  { value: 'each', label: 'One by one' },
  { value: 'level', label: 'By level' },
]
const AFTERWARDS: { value: AfterAnimation['do']; label: string }[] = [
  { value: 'none', label: 'Stays as it is' },
  { value: 'dim', label: 'Changes color on next click' },
  { value: 'hide', label: 'Hides' },
  { value: 'hideNext', label: 'Hides on next click' },
]
const FILE = 'file'
const NO_LIST: AnimationSequence[] = []

const nameOf = (el: Element | undefined) => el?.text.split('\n').find((t) => t.trim())?.trim() || el?.name || 'Object'

/** The inspector's Animations section: what plays on the slide, in order, and how the picked one does. */
export function AnimationsSection({ engine, state, onState }: AnimatingProps & { engine: SlidesEngine }) {
  const { index, list, frames, elements } = useEngineSelector(
    engine,
    (e) => ({ index: e.state.active, list: e.animations(e.state.active), frames: e.state.frames, elements: e.elements }),
    { index: 0, list: NO_LIST, frames: [] as string[], elements: [] as Element[] },
  )
  const [menu, setMenu] = useState<{ x: number; y: number; opener: HTMLElement } | null>(null)
  const rows = rowsOf(list)
  const row = pickedRow(rows, state.picked, frames)
  const els = new Map(elements.map((el) => [el.id, el]))

  // The picked ones stay picked when the list changes under them. In a layout effect, since a
  // passive one from the render before can run after `change` sets `mine` and clear it too soon.
  const was = useRef({ index, list })
  useLayoutEffect(() => {
    const before = was.current
    was.current = { index, list }
    if (before.index === index && before.list !== list && state.picked.length && !mine.current) onState({ picked: placesAfter(before.list, list, state.picked) })
    mine.current = false
  })
  const mine = useRef(false)

  /** Makes changes as one step, each to what the one before left, and picks what they were about. */
  const change = (on: EffectPlace[], ops: ((on: EffectPlace[]) => AnimationOp)[], play = false) => {
    let places = on
    let failed: string | undefined
    engine.run({ cmd: 'beginGroup' })
    try {
      for (const op of ops) {
        const answer = engine.animate(index, op(places))
        if ((failed = answer.error)) break
        places = answer.places ?? []
      }
    } finally {
      engine.run({ cmd: 'endGroup' })
    }
    if (failed) return void showError(failed, 'Couldn’t change the animation')
    mine.current = true
    onState({ picked: places, ...(play ? { playing: { places } } : {}) })
  }

  /** Animates what's selected: the first on a click, the others with it. */
  const add = (cls: EffectClass) => {
    const markup = markupOf(kindsOf(cls).find((k) => k.preset === USUAL[cls])!)
    change([], frames.map((id, i) => () => ({ do: 'add', frame: Number(id), markup, start: i ? 'with' : 'click' })), true)
  }

  const move = (r: Row, to: number) => change(r.places, [(on) => ({ do: 'move', on, to })])
  const at = row ? rows.indexOf(row) : -1
  const [before, after] = [rows[at - 1], rows[at + 1]]
  const beside = (o: Row | undefined) => !!row && !!o && o.places[0][0] === row.places[0][0]

  const drag = useRowDrag(rows, move)

  return (
    <Section
      title="Animations"
      actions={
        <span className="block-head-end">
          {rows.length > 0 && (
            <IconButton label="Play animations" size="sm" onClick={() => onState({ playing: { places: null } })}>
              <Play size={14} />
            </IconButton>
          )}
          <IconButton
            label={frames.length ? 'Add animation' : 'Select an object to animate it'}
            size="sm"
            aria-haspopup="menu"
            disabled={!frames.length}
            onClick={(e) => {
              const r = e.currentTarget.getBoundingClientRect()
              setMenu({ x: r.left, y: r.bottom + 4, opener: e.currentTarget })
            }}
          >
            <Plus size={14} />
          </IconButton>
        </span>
      }
    >
      {rows.length > 0 && (
        <div ref={drag.list}>
          <ActGrid columns={1}>
            {drag.order.map((r) => {
              const { class: cls, frame, start } = r.effect
              const Icon = ICONS[cls as EffectClass] ?? Sparkles
              const label = `${effectLabel(r.effect)}, ${nameOf(frame ? els.get(frame) : undefined)}`
              return (
                <Act
                  key={r.places[0].join()}
                  icon={<Icon size={15} />}
                  label={label}
                  title={r.trigger ? `${label}, on a click on ${nameOf(els.get(r.trigger))}` : label}
                  active={r === row}
                  end={r.click ? <span className="block-count" title={`Click ${r.click}`}>{r.click}</span> : start === 'after' ? <span className="block-count" title="After previous"><Clock size={12} /></span> : undefined}
                  onPointerDown={(e) => drag.press(e, r)}
                  onClick={() => {
                    if (drag.moved()) return
                    onState({ picked: r.places })
                    if (frame && !engine.state.editing && els.has(frame)) engine.run({ cmd: 'selectFrames', ids: [Number(frame)] })
                  }}
                />
              )
            })}
          </ActGrid>
        </div>
      )}
      {state.drawing && (
        <Hint as="p">
          Click to add points, or drag to draw. Double-click to finish. <LinkButton onClick={() => onState({ drawing: null })}>Cancel</LinkButton>
        </Hint>
      )}
      {row && !state.drawing && (
        <>
          <Tools>
            <IconButton label="Play this animation" onClick={() => onState({ picked: row.places, playing: { places: row.places } })}>
              <Play size={15} />
            </IconButton>
            <IconButton label="Play earlier" disabled={!beside(before)} onClick={() => move(row, before.places[0][1])}>
              <ArrowUp size={15} />
            </IconButton>
            <IconButton label="Play later" disabled={!beside(after)} onClick={() => move(row, row.places[0][1] + after.places.length)}>
              <ArrowDown size={15} />
            </IconButton>
            <IconButton label="Remove animation" onClick={() => change(row.places, [(on) => ({ do: 'remove', on })])}>
              <Trash2 size={15} />
            </IconButton>
          </Tools>
          <EffectFields engine={engine} row={row} els={els} change={change} onDraw={() => row.effect.frame && onState({ picked: row.places, drawing: { frames: [row.effect.frame], places: row.places } })} />
        </>
      )}
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            ...CLASSES.map(({ value, label }) => {
              const Icon = ICONS[value]
              return { label, icon: <Icon size={14} />, onSelect: () => add(value) }
            }),
            { label: 'Draw a path', separatorBefore: true, onSelect: () => onState({ drawing: { frames, places: null } }) },
          ]}
        />
      )}
    </Section>
  )
}

/** What the picked effect does, when and for how long. */
function EffectFields({ engine, row, els, change, onDraw }: {
  engine: SlidesEngine
  row: Row
  els: ReadonlyMap<string, Element>
  change: (on: EffectPlace[], ops: ((on: EffectPlace[]) => AnimationOp)[], play?: boolean) => void
  onDraw: () => void
}) {
  const { effect, places, trigger } = row
  const cls = effect.class as EffectClass
  const kind = kindOf(effect)
  const el = effect.frame ? els.get(effect.frame) : undefined
  const text = !!el?.text.trim()
  const kinds = kindsOf(cls).filter((k) => k === kind || !k.text || text)
  const set = (op: Omit<Extract<AnimationOp, { do: 'set' }>, 'do' | 'on'>) => change(places, [(on) => ({ do: 'set', on, ...op })])
  const look = { choice: choiceOf(effect), amount: amountOf(effect) ?? undefined, color: colorOf(effect, engine.theme) ?? undefined, ms: effect.durationMs || undefined }
  const make = (to: EffectKind, over: Parameters<typeof markupOf>[1]) => change(places, [(on) => ({ do: 'replace', on, markup: markupOf(to, { aspect: engine.width / engine.height, ...over }) })], true)
  const starts = [
    { value: 'click', label: 'On click' },
    { value: 'with', label: 'With previous' },
    { value: 'after', label: 'After previous' },
    ...[...els.values()].map((o) => ({ value: `on:${o.id}`, label: `On a click on ${nameOf(o)}` })),
  ]
  const setStart = (value: string) => {
    if (!value.startsWith('on:')) {
      const start = value as SlideEffect['start']
      const leave = trigger && start === 'click'
      return change(places, [...(leave ? [(on: EffectPlace[]): AnimationOp => ({ do: 'trigger', on, trigger: null })] : []), (on) => ({ do: 'set', on, start })])
    }
    change(places, [(on) => ({ do: 'trigger', on, trigger: Number(value.slice(3)) }), (on) => ({ do: 'set', on, start: 'click' })])
  }
  const repeat = String(effect.repeat)
  const paragraphs = el && el.type !== 'table' && el.type !== 'group' ? el.text.split('\n').filter((t) => t.trim()).length : 0
  // One that's done at once has no length to set.
  const instant = effect.durationMs <= 1 && (!kind || kind.ms === 0)
  const custom = cls === 'path' && effect.preset === 0
  const after = effect.after ?? { do: 'none' }
  return (
    <>
      <SelectField
        label="Effect"
        value={custom ? CUSTOM : kind ? String(kind.preset) : effectLabel(effect)}
        options={[...kinds.map((k) => ({ value: String(k.preset), label: k.label })), ...(cls === 'path' ? [{ value: CUSTOM, label: 'Custom path' }] : [])]}
        onChange={(v) => (v === CUSTOM ? onDraw() : make(kinds.find((k) => String(k.preset) === v)!, { color: look.color }))}
      />
      {kind?.choices && <SelectField label={kind.choices.label} value={look.choice} options={kind.choices.options} onChange={(choice) => make(kind, { ...look, choice })} />}
      {kind?.amount && <NumberField label={kind.amount.label} suffix={kind.amount.suffix} min={kind.amount.min} max={kind.amount.max} step={5} value={look.amount ?? null} onCommit={(amount) => make(kind, { ...look, amount })} />}
      {kind?.color && <ColorField value={look.color ?? null} label="Color" onChange={(color) => make(kind, { ...look, color })} />}
      <SelectField label="Start" value={trigger && effect.start === 'click' ? `on:${trigger}` : effect.start} options={starts} onChange={setStart} />
      <div className="grid-2">
        <NumberField label="Lasts" suffix="s" precision={2} step={0.25} min={0.01} max={600} disabled={instant} value={instant ? 0 : effect.durationMs / 1000} onCommit={(s) => set({ durationMs: Math.round(s * 1000) })} />
        <NumberField label="Delay" suffix="s" precision={2} step={0.25} min={0} max={600} value={effect.delayMs / 1000} onCommit={(s) => set({ delayMs: Math.round(s * 1000) })} />
      </div>
      {!instant && (
        <SelectField
          label="Repeat"
          value={repeat}
          options={['1', '2', '3', '4', '5', '10', ...(REPEATS[repeat] ? [] : [repeat]), '0'].map((v) => ({ value: v, label: REPEATS[v] ?? `${v} times` }))}
          onChange={(v) => set({ repeat: Number(v) })}
        />
      )}
      {(paragraphs > 1 || effect.paragraphs) && (
        <BlockRow end={<Switch label="By paragraph" checked={!!effect.paragraphs} onChange={(each) => change(places, [(on) => ({ do: 'paragraphs', on, each })], true)} />}>By paragraph</BlockRow>
      )}
      {text && !instant && !effect.path && (
        <SelectField
          label="Text"
          value={effect.pieces ?? 'whole'}
          options={[{ value: 'whole', label: 'All at once' }, { value: 'words', label: 'By word' }, { value: 'letters', label: 'By letter' }]}
          onChange={(pieces) => change(places, [(on) => ({ do: 'set', on, pieces: pieces as 'whole' | 'words' | 'letters' })], true)}
        />
      )}
      {(el?.type === 'chart' || el?.diagram) && (
        <SelectField
          label={el.diagram ? 'Diagram' : 'Chart'}
          value={row.build ?? 'whole'}
          options={el.diagram ? DIAGRAM_BUILDS : CHART_BUILDS}
          onChange={(by) => change(places, [(on) => ({ do: 'build', on, by: by as AnimationBuild })], true)}
        />
      )}
      {effect.pieces && <NumberField label={effect.pieces === 'words' ? 'Between words' : 'Between letters'} suffix="%" step={5} min={0} max={1000} value={effect.gap ?? 0} onCommit={(gap) => set({ gap })} />}
      <SelectField label="Afterwards" value={after.do} options={AFTERWARDS} onChange={(v) => set({ after: v === 'dim' ? { do: v, color: 'A6A6A6' } : ({ do: v } as AfterAnimation) })} />
      {after.do === 'dim' && <ColorField value={themed(after.color, engine.theme)} label="Color afterwards" onChange={(color) => set({ after: { do: 'dim', color } })} />}
      <SoundField key={places[0].join()} engine={engine} sound={effect.sound ?? { do: 'none' }} onChange={(sound) => change(places, [(on) => ({ do: 'set', on, sound })], sound.do === 'play')} />
      {effect.path && (
        <ActGrid columns={1}>
          <Act icon={<ArrowLeftRight size={15} />} label="Reverse path" onClick={() => change(places, [(on) => ({ do: 'set', on, path: writePath(reversedPath(readPath(effect.path!))) })], true)} />
        </ActGrid>
      )}
    </>
  )
}

/** What's heard as an effect starts: a sound the presentation has, or one from a file. */
function SoundField({ engine, sound, onChange }: { engine: SlidesEngine; sound: AnimationSound; onChange: (sound: AnimationSound) => void }) {
  // A file was asked for, and isn't chosen yet: a web page may open its file chooser only on a click.
  const [choosing, setChoosing] = useState(false)
  // Changes come with a new sound to show, so that's when to look for others.
  const sounds = useMemo(() => soundsIn(engine), [engine, sound])
  const pick = async () => {
    const file = await pickSound()
    if (!file || engine.disposed) return
    const bytes = new Uint8Array(await file.arrayBuffer())
    if (engine.disposed) return
    if (!isWave(bytes)) return void showError('PowerPoint plays only WAV files with animations.', 'Couldn’t add the sound')
    setChoosing(false)
    onChange({ do: 'play', media: engine.doc.addSound(bytes), name: file.name })
  }
  const choose = (v: string) => {
    setChoosing(v === FILE)
    if (v === FILE) void pick()
    else onChange(sounds.find((s) => s.media === v) ?? ({ do: v } as AnimationSound))
  }
  return (
    <>
      <SelectField
        label="Sound"
        value={choosing ? FILE : sound.do === 'play' ? sound.media : sound.do}
        options={[{ value: 'none', label: 'None' }, { value: 'stop', label: 'Stop previous sound' }, ...sounds.map((s) => ({ value: s.media, label: s.name.replace(/\.wav$/i, '') || 'Sound' })), { value: FILE, label: 'From a file…' }]}
        onChange={choose}
      />
      {choosing && (
        <ActGrid columns={1}>
          <Act icon={<Music size={15} />} label="Choose sound" onClick={() => void pick()} />
        </ActGrid>
      )}
    </>
  )
}

/** Rows dragged to another place in their list. */
function useRowDrag(rows: Row[], move: (row: Row, to: number) => void) {
  const list = useRef<HTMLDivElement>(null)
  const [dragged, setDragged] = useState<{ from: number; to: number } | null>(null)
  const moved = useRef(false)
  const stop = useRef<(() => void) | null>(null)
  useEffect(() => () => stop.current?.(), [])
  const order = rows.slice()
  if (dragged && rows[dragged.from]) order.splice(dragged.to, 0, ...order.splice(dragged.from, 1))
  const press = (e: React.PointerEvent, row: Row) => {
    if (e.button !== 0) return
    moved.current = false
    const y0 = e.clientY
    const from = rows.indexOf(row)
    const s = row.places[0][0]
    const mates = rows.flatMap((r, i) => (r.places[0][0] === s ? [i] : []))
    const boxes = [...list.current!.querySelectorAll('.act')].map((b) => b.getBoundingClientRect())
    let to = from
    const onMove = (ev: PointerEvent) => {
      if (!moved.current && Math.abs(ev.clientY - y0) <= 4) return
      moved.current = true
      const over = boxes.findIndex((b) => ev.clientY < b.bottom)
      to = Math.max(mates[0], Math.min(mates[mates.length - 1], over < 0 ? rows.length - 1 : over))
      setDragged({ from, to })
    }
    const end = (ev: PointerEvent) => {
      stop.current?.()
      setDragged(null)
      if (ev.type === 'pointercancel' || to === from) return
      const rest = rows.filter((r) => r !== row && r.places[0][0] === s)
      move(row, rest.slice(0, to - mates[0]).reduce((n, r) => n + r.places.length, 0))
    }
    stop.current = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', end)
      window.removeEventListener('pointercancel', end)
      stop.current = null
    }
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', end)
    window.addEventListener('pointercancel', end)
  }
  return { list, order, press, moved: () => moved.current }
}

/** Puts a path drawn on the slide on shapes, or on the effects it's for. */
export function drawn(engine: SlidesEngine, index: number, { frames, places }: { frames: string[]; places: EffectPlace[] | null }, path: string): EffectPlace[] {
  const markup = alongPath(0, path, 2000)
  if (places) return engine.animate(index, { do: 'replace', on: places, markup }).places ?? []
  let first: EffectPlace[] = []
  engine.run({ cmd: 'beginGroup' })
  try {
    frames.forEach((id, i) => {
      const at = engine.animate(index, { do: 'add', frame: Number(id), markup, start: i ? 'with' : 'click' }).places
      if (!i) first = at ?? []
    })
  } finally {
    engine.run({ cmd: 'endGroup' })
  }
  return first
}
