// The smart sidebar: one page of blocks that never scrolls. A small model picks the ones likeliest to be used next, and
// More has the rest. Nothing moves under the pointer, except when something else is selected.

import { ChevronRight } from 'lucide-react'
import { Fragment, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { PopoverMenu } from '../../components/ui'
import { inspectorBlocks, type TabbedSidebarKind } from '../../state/settings'
import { fitting, type Happened, KNOWN, known, likely, readNets, STEPS, type Moment, type Net, type Step } from './choose'
import { BESIDE, BESIDE_MAIN, HEIGHTS, KEEP, LAST, LAST_LEAST, LEAST, MAIN, OWN, ownBlock, TALL, USED } from './layout'
import modelUrl from './model.bin?url'
import './smart.css'
import { watchDocument } from './watch'

/** Between blocks, as the inspector has them. */
const GAP = 8
/** How long the caret has to rest before the blocks change. */
const SETTLE_MS = 120

let nets: Promise<Record<TabbedSidebarKind, Net>> | null = null
const loadNets = () => (nets ??= fetch(modelUrl).then(async (r) => readNets(await r.arrayBuffer())))

/** For tests that compare ways to choose: ranks the blocks here in place of the model, and which always show. */
export interface Trial {
  rank?: (kind: TabbedSidebarKind, moment: Moment, used: string[], here: string[]) => Promise<Record<string, number>>
  fixed?: Record<TabbedSidebarKind, string[]>
  keep?: number
  least?: number
  /** The names of the blocks used before, in place of what happened. */
  used?: string[]
  /** What happened before, in place of what was noticed. */
  past?: Step[]
  /** What's been noticed. */
  steps?: Step[]
  log?: { at: number; asked: number; shown: string[]; moment: Moment }[]
}
const trial = (): Trial | undefined => (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS ? (window as { __smart?: Trial }).__smart : undefined)

export function SmartBlocks({
  kind,
  blocks,
  aside = [],
  names,
  moment,
  wanted = [],
}: {
  kind: TabbedSidebarKind
  blocks: Partial<Record<string, ReactNode>>
  aside?: readonly string[]
  names?: Partial<Record<string, string>>
  moment: Moment
  /** Blocks somebody asked for, such as Comments with one being written. */
  wanted?: readonly string[]
}) {
  const defs = inspectorBlocks(kind, true)
  const here = useMemo(() => [...KNOWN[kind].flatMap(([, ...ids]) => ids), ...defs.map((b) => b.id).filter((id) => known(kind, id) < 0)], [kind, defs]).filter((id) => blocks[id] != null && blocks[id] !== false && !aside.includes(id))
  const name = (id: string) => names?.[id] ?? (id === 'print-more' ? 'Print options' : (defs.find((b) => b.id === id)?.title ?? defs.find((b) => b.id === id)?.label ?? id))

  const [net, setNet] = useState<Net | null>(null)
  useEffect(() => {
    let live = true
    void loadNets().then(
      (all) => live && setNet(all[kind]),
      () => {},
    )
    return () => {
      live = false
    }
  }, [kind])

  const box = useRef<HTMLDivElement>(null)
  const [room, setRoom] = useState(0)
  /** What's happened so far, oldest first, and since the last of those. */
  const steps = useRef<Step[]>([])
  const after = useRef<Happened | null>(null)
  const [uses, setUses] = useState(0)
  const [ranks, setRanks] = useState<{ on: string; worth: Record<string, number> } | null>(null)
  const over = useRef(false)
  const [left, setLeft] = useState(0)
  const [picked, setPicked] = useState<{ id: string; on: string } | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number; back: HTMLElement | null } | null>(null)
  const sizes = useRef(new Map<string, number>())
  const [measured, setMeasured] = useState(0)
  const [shown, setShown] = useState<readonly string[]>([])

  const thing = `${moment.sel} ${moment.in}`
  const on = `${thing} ${moment.para}`
  const at = useRef(moment)
  useLayoutEffect(() => {
    at.current = moment
  })
  const now = (): Step => {
    const was = steps.current.at(-1)?.moment
    return { moment: at.current, after: after.current, fresh: !was || was.sel !== at.current.sel || was.in !== at.current.in || was.para !== at.current.para }
  }
  const happened = (what: Happened) => {
    const step = now()
    // Typing a word is one thing, not a letter at a time.
    if (typeof what === 'string' && what === after.current && !step.fresh) return
    steps.current = [...steps.current.slice(1 - STEPS), step]
    after.current = what
    const t = trial()
    if (t?.steps) t.steps = [...steps.current, now()]
    // The rest only change the guess once somebody moves, so that nothing moves while they type.
    if (typeof what === 'object') setUses((n) => n + 1)
  }
  const tell = useRef(happened)
  useEffect(() => {
    tell.current = happened
  })
  useEffect(() => (box.current ? watchDocument(kind, box.current, (what) => tell.current(what)) : undefined), [kind])
  const hereKey = here.join()
  const wantedKey = wanted.join()
  const sizeOf = (id: string) => sizes.current.get(`${id} ${thing}`) ?? sizes.current.get(id) ?? HEIGHTS[kind][id] ?? 120

  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    const watch = new ResizeObserver(() => setRoom(el.clientHeight))
    watch.observe(el)
    setRoom(el.clientHeight)
    return () => watch.disconnect()
  }, [])

  // How likely each block is, by the model or by what a test put in its place.
  const by = trial()?.rank
  const askedAt = useRef(0)
  useEffect(() => {
    if (!by) return
    let live = true
    askedAt.current = performance.now()
    const timer = setTimeout(() => {
      void by(kind, moment, trial()?.used ?? [...steps.current.map((s) => s.after), after.current].flatMap((w) => (w && typeof w === 'object' ? [KNOWN[kind][w.block][0]] : [])), here).then((worth) => live && setRanks({ on: thing, worth }), () => {})
    }, SETTLE_MS)
    return () => {
      live = false
      clearTimeout(timer)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [by, on, hereKey, uses])

  const before = useRef<{ thing: string; here: string; wanted: string; room: number; measured: number; picked: unknown }>({ thing: '', here: '', wanted: '', room: 0, measured: 0, picked: null })
  useLayoutEffect(() => {
    if (!room || (!net && !by)) return
    const was = before.current
    const state = { thing, here: hereKey, wanted: wantedKey, room, measured, picked }
    const must = was.thing !== thing || was.here !== hereKey || was.wanted !== wantedKey || was.room !== room || was.measured !== measured || was.picked !== picked
    const choose = () => {
      before.current = state
      const numbers = [...new Set(here.map((id) => known(kind, id)).filter((i) => i >= 0))]
      const { used: told, past } = trial() ?? {}
      if (told) {
        steps.current = told.map((_, i) => ({ moment, fresh: !i, after: i ? { block: KNOWN[kind].findIndex(([name]) => name === told[i - 1]), here: true } : null }))
        after.current = told.length ? { block: KNOWN[kind].findIndex(([name]) => name === told.at(-1)), here: true } : null
      }
      if (past) {
        steps.current = past.slice(0, -1)
        after.current = past.at(-1)!.after
      }
      const p = by ? null : likely(net!, kind, [...steps.current, now()], numbers)
      const own = ownBlock(kind, moment)
      const guess = (id: string) => {
        if (by) return ranks?.worth[id] ?? (ranks ? 0 : 0.01)
        const i = known(kind, id)
        return i < 0 ? 0 : p!.get(i)!
      }
      const uses = [...steps.current.map((step) => step.after), after.current].flatMap((what) => (what && typeof what === 'object' && what.here ? [what.block] : []))
      const worth = (id: string) => guess(id) + (id === own ? OWN : 0) + (id === BESIDE_MAIN[kind] ? BESIDE : 0) + (known(kind, id) === uses.at(-1) ? USED : known(kind, id) === uses.at(-2) ? USED / 2 : 0)
      const t = trial()
      const main = MAIN[kind]
      const fixed = (t?.fixed?.[kind] ?? (room >= TALL ? [main] : [])).filter((id) => here.includes(id))
      const keep = t?.keep ?? KEEP
      // What was asked for or picked goes in before anything else.
      const first = [...new Set([...wanted.filter((id) => here.includes(id)), ...(picked && picked.on === thing && here.includes(picked.id) ? [picked.id] : []), ...fixed])]
      let rest = room
      const sure = first.filter((id) => {
        const h = sizeOf(id) + GAP
        if (h > rest) return false
        rest -= h
        return true
      })
      const others = here.filter((id) => !sure.includes(id)).filter((id) => worth(id) >= (LAST.includes(id) ? LAST_LEAST : (t?.least ?? LEAST))).map((id) => ({ id, height: sizeOf(id) + GAP, worth: worth(id) + (shown.includes(id) ? keep : 0) }))
      const fit = fitting(others.filter((b) => b.worth > 0), rest)
      const picks = here.filter((id) => sure.includes(id) || fit.has(id))
      // Always in the same order, so that a block is found where it was last time.
      const place = (id: string) => (id === main ? 0 : LAST.includes(id) ? 2 : 1)
      const next = picks.sort((a, b) => place(a) - place(b))
      if (next.join() !== shown.join()) {
        setShown(next)
        t?.log?.push({ at: performance.now(), asked: askedAt.current, shown: next, moment })
      }
    }
    // A block grew under the pointer, such as one that opened a grid: only the lowest others make room for it.
    const grew = was.measured !== measured && was.thing === thing && was.here === hereKey && was.wanted === wantedKey && was.room === room && was.picked === picked
    if (grew && over.current) {
      before.current = state
      const stay = [...shown]
      const height = () => stay.reduce((sum, id) => sum + sizeOf(id) + GAP, -GAP)
      for (let i = stay.length - 1; i > 0 && height() > room; i--) if (stay[i] !== picked?.id && !wanted.includes(stay[i])) stay.splice(i, 1)
      if (height() <= room) return setShown(stay)
    }
    if (must) return choose()
    // The same thing is selected, so it's only a better guess: not while somebody may be reaching for a button.
    if (over.current) return
    const timer = setTimeout(choose, by ? 0 : SETTLE_MS)
    return () => clearTimeout(timer)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [net, by, ranks, on, thing, hereKey, wantedKey, room, uses, left, picked, measured])

  // Blocks say how tall they really are once they've drawn. One that grew too tall for the rest sends others to More.
  const list = useRef<HTMLDivElement>(null)
  const tooTall = useRef('')
  const visible = shown.filter((id) => here.includes(id))
  const visibleKey = visible.join()
  useLayoutEffect(() => {
    const el = list.current
    if (!el) return
    const read = () => {
      let sum = 0
      let now = ''
      for (const child of el.children as Iterable<HTMLElement>) {
        const h = child.offsetHeight
        const id = child.dataset.block!
        sum += h + (h ? GAP : 0)
        if (!h) continue
        now += `${id} ${h} `
        sizes.current.set(`${id} ${thing}`, h)
        sizes.current.set(id, h)
      }
      // Asks once for the same blocks at the same heights: one that can't fit alone would ask forever.
      const over = sum - GAP > room ? `${now}${room}` : ''
      if (over && over !== tooTall.current) setMeasured((n) => n + 1)
      tooTall.current = over
    }
    const watch = new ResizeObserver(read)
    for (const child of el.children) watch.observe(child)
    read()
    return () => watch.disconnect()
  }, [visibleKey, thing, room])

  const rest = here.filter((id) => !visible.includes(id))
  /** A control was used in a block. */
  const use = (e: { target: EventTarget }, click: boolean) => {
    const t = e.target as HTMLElement
    const id = t.closest<HTMLElement>('[data-block]')?.dataset.block
    const control = click ? t.closest('button:not(.section-title)') : t.closest('select, input, textarea')
    const i = id ? known(kind, id) : -1
    if (!control || i < 0) return
    happened({ block: i, here: true })
  }
  return (
    <div
      className="smart-blocks"
      onPointerEnter={() => (over.current = true)}
      onPointerLeave={() => {
        over.current = false
        setLeft((n) => n + 1)
      }}
    >
      <div className="smart-room" ref={box}>
        <div className="smart-list" ref={list} onClickCapture={(e) => use(e, true)} onChangeCapture={(e) => use(e, false)}>
          {visible.map((id) => (
            <div key={id} data-block={id}>
              <Fragment>{blocks[id]}</Fragment>
            </div>
          ))}
        </div>
      </div>
      {rest.length > 0 && (
        <button
          type="button"
          className="act smart-more"
          aria-haspopup="menu"
          onMouseDown={(e) => e.preventDefault() /* the document keeps the keyboard */}
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            // The menu takes the keyboard, and gives it back to the document.
            const from = document.activeElement
            setMenu({ x: r.left, y: r.top - 4, back: from instanceof HTMLElement && from !== document.body ? from : e.currentTarget })
          }}
        >
          <span className="act-label">More</span>
          <ChevronRight size={14} />
        </button>
      )}
      {menu && <PopoverMenu anchor={menu} opener={menu.back} onClose={() => setMenu(null)} items={rest.map((id) => ({ label: name(id), onSelect: () => setPicked({ id, on: thing }) }))} />}
    </div>
  )
}
