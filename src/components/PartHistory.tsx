// One paragraph's, slide's or range's history, in the right-hand panel in place of the
// inspector: the part as it was at each saved version where it changed, a timeline of those
// changes to drag through, and Restore, which puts back just that part as one undoable change.
// See lib/partHistory.ts for how a part is found in each version.

import './part-history.css'
import { X } from 'lucide-react'
import { Fragment, useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { tabEngines } from '../collab/state'
import type { SheetsEngine } from '../engine/sheets/engine'
import { columnName } from '../engine/sheets/engine'
import type { SlidesEngine } from '../engine/slides/engine'
import { SlideImage } from '../engine/slides/SlideImage'
import type { WordEngine } from '../engine/word/engine'
import { holdEngine, loadEngine } from '../engine/load'
import { focusInPlace } from '../lib/inPlace'
import { partChanges, partKey, whoName, type Part, type PartChange } from '../lib/partHistory'
import type { FileVersion } from '../lib/platform'
import { readVersion } from '../lib/protection'
import { closePartHistory, usePartHistory } from '../state/partHistory'
import { useWorkspace, type DocTab } from '../state/workspace'
import { Button, IconButton, Section, Spinner } from './ui'
import { dayName, timeOf, Timeline } from './VersionTimeline'

const NOUN: Record<Part['kind'], string> = { paragraph: 'paragraph', slide: 'slide', range: 'range' }

/** "Today at 10:27", "Yesterday at 9:05", "18 Nov at 10:39". */
const at = (time: number) => `${dayName(time, true)} at ${timeOf(time)}`

const sourceNote = (c: PartChange) =>
  c.who.kind === 'before' ? 'Before Writan first saved it' : c.who.kind === 'app' ? 'Changed in another app' : whoName(c.who)

/** The part's hash in the document as it is now. */
function liveState(tab: DocTab, part: Part): string | null {
  const engine = tabEngines.get(tab.id)
  if (!engine) return null
  try {
    if (part.kind === 'paragraph') return (JSON.parse((engine as WordEngine).doc.paragraphStates()) as Record<string, string>)[part.id] ?? null
    if (part.kind === 'slide') return (engine as SlidesEngine).doc.slideHash(part.id) ?? null
    return (engine as SheetsEngine).doc.rangeHash(part.sheet, part.r0, part.c0, part.r1, part.c1) ?? null
  } catch {
    return null
  }
}

/** Re-renders on every change to the tab's document, so "now" stays now. */
function useEngineTick(tabId: string) {
  const engine = tabEngines.get(tabId) as (WordEngine | SlidesEngine | SheetsEngine) | undefined
  return useSyncExternalStore(engine?.subscribe ?? noSubscribe, engine?.getTick ?? zero)
}
const noSubscribe = () => () => {}
const zero = () => 0

export default function PartHistory({ tab }: { tab: DocTab }) {
  const part = usePartHistory((s) => s.part)!
  const path = tab.path!
  const name = path.split(/[\\/]/).pop() ?? ''
  const key = partKey(part)
  const [changes, setChanges] = useState<PartChange[] | null>(null)
  const [read, setRead] = useState<{ done: number; of: number } | null>(null)
  // The change picked, newest first, like the timeline's versions.
  const [index, setIndex] = useState(0)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<string | null>(null)
  const [generation, setGeneration] = useState(0)
  const tick = useEngineTick(tab.id)
  const now = useMemo(() => liveState(tab, part), [tab, part, tick]) // eslint-disable-line react-hooks/exhaustive-deps

  // Another part, or another file: start over.
  useEffect(() => {
    setChanges(null)
    setRead(null)
    setIndex(0)
    setMessage(null)
  }, [path, key])

  // A save makes a version: read again once it's written, keeping what's shown meanwhile.
  const dirty = useWorkspace((s) => s.tabs.find((t) => t.id === tab.id)?.dirty ?? false)
  const wasDirty = useRef(dirty)
  useEffect(() => {
    if (wasDirty.current && !dirty) {
      const t = window.setTimeout(() => setGeneration((g) => g + 1), 300)
      wasDirty.current = dirty
      return () => window.clearTimeout(t)
    }
    wasDirty.current = dirty
    return undefined
  }, [dirty])

  useEffect(() => {
    let live = true
    void partChanges(
      path,
      name,
      part,
      (list, done, of) => {
        if (!live) return
        setChanges(list)
        setRead({ done, of })
      },
      () => live,
    ).then(
      (list) => {
        if (!live || !list) return
        setChanges(list)
        setRead(null)
      },
      (err) => {
        if (!live) return
        console.warn('part history', err)
        setChanges((now) => now ?? [])
        setRead(null)
        setMessage('The versions couldn’t be read.')
      },
    )
    return () => {
      live = false
    }
    // `part` is the same part while its key is.
  }, [path, name, key, generation]) // eslint-disable-line react-hooks/exhaustive-deps

  // Newest first, for the timeline.
  const newestFirst = useMemo(() => (changes ? [...changes].reverse() : []), [changes])
  const versions = useMemo(() => newestFirst.map((c) => c.version), [newestFirst])
  const change = newestFirst[Math.min(index, newestFirst.length - 1)] ?? null

  const root = useRef<HTMLDivElement>(null)
  /** Gives the keyboard back to the document, so undo and typing go there. */
  const toDocument = useCallback(() => {
    const bench = root.current?.closest('.workbench')
    // A workbook's grid, not its formula bar, which comes first.
    const input = bench?.querySelector<HTMLElement>('.canvas .sg-input') ?? bench?.querySelector<HTMLElement>('.canvas [data-engine-input]')
    if (input) focusInPlace(input)
  }, [])

  const close = useCallback(() => {
    toDocument()
    closePartHistory()
  }, [toDocument])

  // The paragraph is marked in the document while its history is open.
  useEffect(() => {
    if (part.kind !== 'paragraph') return
    const engine = tabEngines.get(tab.id) as WordEngine | undefined
    if (!engine) return
    let revision = -1
    const mark = () => {
      if (engine.disposed || engine.revision === revision) return
      revision = engine.revision
      const list = JSON.parse(engine.doc.paragraphs()) as { path: number[]; text: string; paraId?: string | null }[]
      const p = list.find((x) => x.paraId === part.id)
      engine.markStyles.history = { color: 'rgba(79, 140, 255, 0.16)' }
      engine.run({ cmd: 'setMarks', set: 'history', marks: p?.text ? [['0', p.path, 0, p.text.length]] : [] })
    }
    mark()
    const stop = engine.subscribe(mark)
    return () => {
      stop()
      if (engine.disposed) return
      delete engine.markStyles.history
      engine.run({ cmd: 'setMarks', set: 'history', marks: [] })
    }
  }, [tab.id, part])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !document.querySelector('.menu, .modal-layer')) close()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [close])

  const restore = async () => {
    if (!change?.state) return
    const engine = tabEngines.get(tab.id)
    if (!engine) return
    setBusy(true)
    setMessage(null)
    try {
      const bytes = await readVersion(path, change.version.id)
      let result: string
      if (part.kind === 'range') {
        const sheets = engine as SheetsEngine
        const on = sheets.sheets.findIndex((s) => s.name === part.sheet)
        if (on >= 0 && sheets.isLocked(on, part)) return setMessage('These cells are locked. Unprotect the sheet first.')
      }
      if (part.kind === 'paragraph') result = (engine as WordEngine).doc.restoreParagraph(bytes, part.id)
      else if (part.kind === 'slide') result = (engine as SlidesEngine).doc.restoreSlide(bytes, part.id)
      else result = (engine as SheetsEngine).doc.restoreRange(bytes, name, part.sheet, part.r0, part.c0, part.r1, part.c1)
      engine.refresh()
      if (result === 'done' || result === 'same') toDocument()
      if (result === 'notInDocument') setMessage(`This ${NOUN[part.kind]} isn’t in the document any more.`)
      else if (result === 'hasParts') setMessage('It had a chart, diagram or video that changed since. Open the whole version from Version History instead.')
      else if (result === 'notInVersion') setMessage(`That version hasn’t got this ${NOUN[part.kind]}.`)
    } catch (err) {
      setMessage(err instanceof Error ? err.message : String(err))
    } finally {
      setBusy(false)
    }
  }

  const title = part.kind === 'paragraph' ? 'Paragraph history' : part.kind === 'slide' ? `Slide ${part.number} history` : `${rangeName(part)} history`
  const isNow = !!change && change.state === now
  const loading = changes === null || (!!read && read.done < read.of)
  return (
    <div className="ph" ref={root}>
      <Section
        title={title}
        actions={
          <IconButton label="Close (Esc)" size="sm" onClick={close}>
            <X size={14} />
          </IconButton>
        }
      >
        {changes === null ? (
          <div className="ph-center">
            <Spinner />
          </div>
        ) : !newestFirst.length ? (
          <p className="ed-empty">{loading ? 'Reading versions…' : `No saved version has this ${NOUN[part.kind]} yet.`}</p>
        ) : (
          <>
            <div className="ph-preview" data-kind={part.kind}>
              {change?.state === null ? (
                <p className="ed-empty">{`Not in this version.`}</p>
              ) : change ? (
                <Preview key={change.version.id} tab={tab} part={part} version={change.version} tick={tick} />
              ) : null}
            </div>
            {change && (
              <p className="ph-when">
                <span>{at(change.version.time)}</span>
                <span className="faint">{sourceNote(change)}</span>
              </p>
            )}
            <div
              onKeyDown={(e) => {
                // On the timeline, the arrow keys step through the changes, oldest on the left.
                if (!(e.target instanceof Element) || !e.target.closest('[role=slider]')) return
                const last = versions.length - 1
                const to = { ArrowLeft: index + 1, ArrowUp: index + 1, ArrowRight: index - 1, ArrowDown: index - 1, Home: last, End: 0 }[e.key]
                if (to === undefined) return
                e.preventDefault()
                setIndex(Math.max(0, Math.min(last, to)))
              }}
            >
              <Timeline versions={versions} index={Math.min(index, versions.length - 1)} onPick={(i) => setIndex(Math.max(0, Math.min(versions.length - 1, i)))} label={`Changes to this ${NOUN[part.kind]}, oldest to newest`} />
            </div>
            <div className="ph-actions">
              {loading && read ? <span className="faint ph-reading">{`Reading ${read.done} of ${read.of}`}</span> : <span />}
              <Button
                variant="primary"
                disabled={busy || !change?.state || isNow}
                title={isNow ? `This is how the ${NOUN[part.kind]} is now` : undefined}
                onClick={() => void restore()}
              >
                Restore
              </Button>
            </div>
          </>
        )}
        {message && (
          <p className="ph-message" role="alert">
            {message}
          </p>
        )}
        {changes !== null && !newestFirst.length && !loading && (
          <div className="ph-actions">
            <span />
            <Button onClick={() => setGeneration((g) => g + 1)}>Check again</Button>
          </div>
        )}
      </Section>
    </div>
  )
}

function rangeName(p: Extract<Part, { kind: 'range' }>) {
  const a = `${columnName(p.c0)}${p.r0 + 1}`
  const b = `${columnName(p.c1)}${p.r1 + 1}`
  return a === b ? a : `${a}:${b}`
}

/** The part as it is in `version`. */
function Preview({ tab, part, version, tick }: { tab: DocTab; part: Part; version: FileVersion; tick: number }) {
  if (part.kind === 'paragraph') return <ParagraphPreview tab={tab} part={part} version={version} tick={tick} />
  if (part.kind === 'slide') return <SlidePreview tab={tab} part={part} version={version} />
  return <RangePreview tab={tab} part={part} version={version} tick={tick} />
}

/** A version's bytes, read once per version. */
function useVersionBytes(path: string, id: string) {
  const [bytes, setBytes] = useState<Uint8Array | null | 'failed'>(null)
  useEffect(() => {
    let live = true
    setBytes(null)
    readVersion(path, id).then(
      (b) => live && setBytes(b),
      () => live && setBytes('failed'),
    )
    return () => {
      live = false
    }
  }, [path, id])
  return bytes
}

// ── Paragraphs: the text as it was, marked against the text now

type Piece = { text: string; kind: 'same' | 'was' | 'now' }

/** Words of `was` and `now`, the ones only in one of them marked: a version against the document. */
export function wordDiff(was: string, now: string): Piece[] {
  const a = was.split(/(\s+)/).filter(Boolean)
  const b = now.split(/(\s+)/).filter(Boolean)
  // Too long to compare word by word: the version as it is.
  if (a.length * b.length > 400_000) return [{ text: was, kind: 'was' }]
  const lcs: Uint16Array[] = Array.from({ length: a.length + 1 }, () => new Uint16Array(b.length + 1))
  for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1])
  const out: Piece[] = []
  const push = (text: string, kind: Piece['kind']) => {
    const last = out[out.length - 1]
    if (last?.kind === kind) last.text += text
    else out.push({ text, kind })
  }
  let i = 0
  let j = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) {
      push(a[i++], 'same')
      j++
    } else if (lcs[i + 1][j] >= lcs[i][j + 1]) push(a[i++], 'was')
    else push(b[j++], 'now')
  }
  while (i < a.length) push(a[i++], 'was')
  while (j < b.length) push(b[j++], 'now')
  return out
}

function ParagraphPreview({ tab, part, version, tick }: { tab: DocTab; part: Extract<Part, { kind: 'paragraph' }>; version: FileVersion; tick: number }) {
  const bytes = useVersionBytes(tab.path!, version.id)
  const [was, setWas] = useState<string | null | undefined>(undefined)
  useEffect(() => {
    if (!bytes || bytes === 'failed') {
      setWas(bytes === 'failed' ? null : undefined)
      return
    }
    let live = true
    const release = holdEngine('word')
    loadEngine('word')
      .then((m) => live && setWas(m.paragraphText(bytes, part.id) ?? null))
      .catch(() => live && setWas(null))
      .finally(release)
    return () => {
      live = false
    }
  }, [bytes, part.id])
  const now = useMemo(() => {
    const engine = tabEngines.get(tab.id) as WordEngine | undefined
    if (!engine) return ''
    const list = JSON.parse(engine.doc.paragraphs()) as { paraId?: string | null; text: string }[]
    return list.find((p) => p.paraId === part.id)?.text ?? ''
  }, [tab.id, part.id, tick]) // eslint-disable-line react-hooks/exhaustive-deps
  if (was === undefined) return <Spinner />
  if (was === null) return <p className="ed-empty">This version couldn’t be read.</p>
  const pieces = wordDiff(was.replace(/￼/g, '▫'), now.replace(/￼/g, '▫'))
  return (
    <p className="ph-text" aria-label="The paragraph in this version">
      {pieces.map((p, i) =>
        p.kind === 'same' ? (
          <Fragment key={i}>{p.text}</Fragment>
        ) : p.kind === 'was' ? (
          <mark key={i} className="ph-was" title="Comes back on restore">
            {p.text}
          </mark>
        ) : (
          <del key={i} className="ph-now" title="Goes on restore">
            {p.text}
          </del>
        ),
      )}
      {!was && !now && <span className="faint">Empty paragraph</span>}
    </p>
  )
}

// ── Slides: the slide drawn from the version

function SlidePreview({ tab, part, version }: { tab: DocTab; part: Extract<Part, { kind: 'slide' }>; version: FileVersion }) {
  const bytes = useVersionBytes(tab.path!, version.id)
  const [shown, setShown] = useState<{ engine: SlidesEngine; index: number } | null | 'failed'>(null)
  const box = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(240)
  useEffect(() => {
    const el = box.current
    if (!el) return
    const ro = new ResizeObserver(() => setWidth(Math.max(120, el.clientWidth)))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  useEffect(() => {
    if (!bytes) return
    if (bytes === 'failed') {
      setShown('failed')
      return
    }
    let live = true
    let opened: SlidesEngine | null = null
    void import('../engine/slides/engine')
      .then(({ SlidesEngine }) => SlidesEngine.open(bytes))
      .then(
        (engine) => {
          if (!live) return engine.dispose()
          opened = engine
          const index = engine.doc.slideIndex(part.id)
          setShown(index === undefined ? 'failed' : { engine, index })
        },
        () => live && setShown('failed'),
      )
    return () => {
      live = false
      opened?.dispose()
    }
  }, [bytes, part.id])
  return (
    <div ref={box} className="ph-slide">
      {shown === 'failed' ? (
        <p className="ed-empty">This version couldn’t be read.</p>
      ) : shown ? (
        <SlideImage engine={shown.engine} index={shown.index} revision={0} width={width} lazy={false} />
      ) : (
        <Spinner />
      )}
    </div>
  )
}

// ── Ranges: the cells as they were, the ones that differ from now marked

const MAX_ROWS = 30
const MAX_COLS = 8

function RangePreview({ tab, part, version, tick }: { tab: DocTab; part: Extract<Part, { kind: 'range' }>; version: FileVersion; tick: number }) {
  const bytes = useVersionBytes(tab.path!, version.id)
  const name = tab.path!.split(/[\\/]/).pop() ?? ''
  // What's shown is capped; the rest is counted.
  const r1 = Math.min(part.r1, part.r0 + MAX_ROWS - 1)
  const c1 = Math.min(part.c1, part.c0 + MAX_COLS - 1)
  const [was, setWas] = useState<string[][] | null | undefined>(undefined)
  useEffect(() => {
    if (!bytes || bytes === 'failed') {
      setWas(bytes === 'failed' ? null : undefined)
      return
    }
    let live = true
    const release = holdEngine('sheets')
    loadEngine('sheets')
      .then((m) => {
        const json = m.rangeText(bytes, name, part.sheet, part.r0, part.c0, r1, c1)
        if (live) setWas(json ? (JSON.parse(json) as string[][]) : null)
      })
      .catch(() => live && setWas(null))
      .finally(release)
    return () => {
      live = false
    }
  }, [bytes, name, part.sheet, part.r0, part.c0, r1, c1])
  const now = useMemo(() => {
    const engine = tabEngines.get(tab.id) as SheetsEngine | undefined
    const sheet = engine?.sheets.findIndex((s) => s.name === part.sheet) ?? -1
    if (!engine || sheet < 0) return null
    return engine.rangeSnapshot(sheet, `${columnName(part.c0)}${part.r0 + 1}:${columnName(c1)}${r1 + 1}`)?.rows.map((r) => r.map((c) => c.text)) ?? null
  }, [tab.id, part, r1, c1, tick]) // eslint-disable-line react-hooks/exhaustive-deps
  if (was === undefined) return <Spinner />
  if (was === null) return <p className="ed-empty">This version couldn’t be read.</p>
  const more = [part.r1 - r1 > 0 && `${part.r1 - r1} more rows`, part.c1 - c1 > 0 && `${part.c1 - c1} more columns`].filter(Boolean).join(', ')
  return (
    <>
      <div className="ph-cells-scroll">
        <table className="ph-cells">
          <thead>
            <tr>
              <th />
              {was[0]?.map((_, c) => <th key={c}>{columnName(part.c0 + c)}</th>)}
            </tr>
          </thead>
          <tbody>
            {was.map((row, r) => (
              <tr key={r}>
                <th>{part.r0 + r + 1}</th>
                {row.map((text, c) => {
                  const differs = (now?.[r]?.[c] ?? '') !== text
                  return (
                    <td key={c} data-differs={differs || undefined} title={differs ? `Now: ${now?.[r]?.[c] || 'empty'}` : undefined}>
                      {text}
                    </td>
                  )
                })}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {more && <p className="faint ph-more">{`And ${more}`}</p>}
    </>
  )
}
