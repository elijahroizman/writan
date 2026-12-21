// Misspelled words in a Word document, underlined with the engine's marks (set `spelling`) a
// moment after typing stops. The word being typed waits until the caret leaves it.
//
// Checking is incremental: edits extract, tokenize, and patch only the dirty top-level blocks
// reported by the WASM engine, while initial open checks the visible viewport first and streams
// the remaining blocks in idle chunks.

import { misspelled, onSpellingChanged, spellingAvailable, wordsIn } from '../../lib/spelling'
import type { WordEngine } from './engine'

export const SPELLING = 'spelling'
/** Underlining every word of a pasted foreign-language page is no help; Word stops too. */
export const MAX_MARKS = 2000
/** Blocks checked per idle background chunk during a full-document sweep. */
const IDLE_CHUNK_BLOCKS = 64
/** Fallback initial viewport window when pagination has not laid out pages yet. */
const INITIAL_FALLBACK_BLOCKS = 32

export interface SpellingMark {
  path: number[]
  start: number
  end: number
  word: string
}

/** The misspelled words now underlined, by mark id. */
export const spellingMarks = new WeakMap<WordEngine, Map<string, SpellingMark>>()

type SpellDelta =
  | { kind: 'clean'; blockCount: number }
  | { kind: 'full'; blockCount: number }
  | {
      kind: 'blocks'
      first: number
      end: number
      oldEnd: number
      delta: number
      blockCount: number
      paragraphs: [number[], string][]
    }

interface WaitingWord {
  block: number
  path: number[]
  pathKey: string
  start: number
  end: number
  word: string
}

/**
 * Updates queued unchecked block ranges `[lo, hi)` after top-level blocks `[first, oldEnd)`
 * were replaced with `[first, oldEnd + delta)` (which are being checked immediately and thus
 * removed from the pending queue).
 */
export function shiftPendingRanges(
  ranges: readonly [number, number][],
  first: number,
  oldEnd: number,
  delta: number,
): [number, number][] {
  const out: [number, number][] = []
  for (const [lo, hi] of ranges) {
    if (lo < first) {
      const preHi = Math.min(hi, first)
      if (lo < preHi) out.push([lo, preHi])
    }
    if (hi > oldEnd) {
      const postLo = Math.max(lo, oldEnd) + delta
      const postHi = hi + delta
      if (postLo < postHi) out.push([postLo, postHi])
    }
  }
  return out
}

/**
 * Builds an ordered list of block ranges `[lo, hi)` covering `[0, blockCount)`, starting with
 * the visible viewport range (if any), then following blocks, then preceding blocks.
 */
export function prioritizeBlockRanges(
  blockCount: number,
  visible: readonly [number, number] | null,
): [number, number][] {
  if (blockCount <= 0) return []
  let visStart = 0
  let visEnd = Math.min(blockCount, INITIAL_FALLBACK_BLOCKS)
  if (visible && visible[1] > visible[0]) {
    visStart = Math.max(0, Math.min(blockCount, visible[0]))
    visEnd = Math.max(visStart, Math.min(blockCount, visible[1]))
  }
  const ranges: [number, number][] = []
  if (visEnd > visStart) ranges.push([visStart, visEnd])
  if (visEnd < blockCount) ranges.push([visEnd, blockCount])
  if (visStart > 0) ranges.push([0, visStart])
  return ranges
}

function sameCaretTuple(
  a: readonly [number, number, number, number] | undefined,
  b: readonly [number, number, number, number] | undefined,
): boolean {
  if (a === b) return true
  if (!a || !b) return false
  return a[0] === b[0] && a[1] === b[1] && a[2] === b[2] && a[3] === b[3]
}

/** Starts checking `engine`'s document; the returned function stops. */
export function watchSpelling(engine: WordEngine): () => void {
  if (!spellingAvailable()) return () => {}
  engine.markStyles[SPELLING] = { color: 'transparent', squiggle: true }

  const marks = new Map<string, SpellingMark>()
  const marksByBlock = new Map<number, string[]>()
  spellingMarks.set(engine, marks)

  let nextId = 0
  let timer = 0
  let idleHandle = 0
  let idleIsRic = false
  let stopped = false
  let inFlight = false
  let rerunDelay: number | null = null
  let checkedRevision = -1
  let scheduledRevision = -1
  let spellingEpoch = 0
  let forceFull = false
  let pendingRanges: [number, number][] = []
  /** A misspelled word left alone because the caret was at its end, still being typed. */
  let waiting: WaitingWord | null = null
  let lastCaretTuple: readonly [number, number, number, number] | undefined = undefined

  const cancelIdle = () => {
    if (!idleHandle) return
    if (idleIsRic && typeof window.cancelIdleCallback === 'function') {
      window.cancelIdleCallback(idleHandle)
    } else {
      window.clearTimeout(idleHandle)
    }
    idleHandle = 0
    idleIsRic = false
  }

  const readCaret = () => {
    if (engine.state.hasSelection || engine.state.headerFooter !== null || engine.state.note !== null) {
      return null
    }
    const sel = JSON.parse(engine.doc.selection()) as {
      anchor: [number[], number]
      focus: [number[], number]
      body: boolean
    }
    const collapsed = sel.anchor[0].join('.') === sel.focus[0].join('.') && sel.anchor[1] === sel.focus[1]
    return collapsed && sel.body ? { path: sel.focus[0].join('.'), offset: sel.focus[1] } : null
  }

  /** Removes a single mark from the block farthest from `targetBlock` to keep local edits underlined under the cap. */
  const evictDistantMark = (targetBlock: number): { id: string; block: number } | null => {
    let bestBlock = -1
    let bestDist = -1
    for (const [b, ids] of marksByBlock) {
      if (ids.length === 0 || b === targetBlock) continue
      const dist = Math.abs(b - targetBlock)
      if (dist > bestDist || (dist === bestDist && b > bestBlock)) {
        bestDist = dist
        bestBlock = b
      }
    }
    if (bestBlock < 0) return null
    const ids = marksByBlock.get(bestBlock)!
    const id = ids.pop()!
    if (ids.length === 0) marksByBlock.delete(bestBlock)
    marks.delete(id)
    return { id, block: bestBlock }
  }

  const enqueueBlockRange = (lo: number, hi: number) => {
    if (lo >= hi) return
    for (const [rLo, rHi] of pendingRanges) {
      if (lo >= rLo && hi <= rHi) return
    }
    pendingRanges.push([lo, hi])
  }

  const addMark = (
    m: SpellingMark,
    allowEvict: boolean,
    evicted: string[],
    evictedBlocks: number[],
    pendingAdded?: Map<string, SpellingMark>,
  ): [string, SpellingMark] | null => {
    if (marks.size >= MAX_MARKS) {
      if (!allowEvict) return null
      const drop = evictDistantMark(m.path[0] ?? 0)
      if (!drop) return null
      // If the evicted mark was created during this same patch, cancel its addition
      // instead of sending its id in removeIds (Rust removes before appending).
      if (pendingAdded?.has(drop.id)) {
        pendingAdded.delete(drop.id)
      } else {
        evicted.push(drop.id)
      }
      evictedBlocks.push(drop.block)
    }
    const id = String(++nextId)
    marks.set(id, m)
    const block = m.path[0] ?? 0
    let list = marksByBlock.get(block)
    if (!list) {
      list = []
      marksByBlock.set(block, list)
    }
    list.push(id)
    pendingAdded?.set(id, m)
    return [id, m]
  }

  /** Removes marks in `[first, oldEnd)` and shifts marks at `>= oldEnd` by `+delta`. Returns whether any mark changed. */
  const shiftLocalMarks = (first: number, oldEnd: number, delta: number): boolean => {
    if (first >= oldEnd && delta === 0) return false
    let touched = false
    const nextByBlock = new Map<number, string[]>()
    for (const [block, ids] of marksByBlock) {
      if (block >= first && block < oldEnd) {
        touched = true
        for (const id of ids) marks.delete(id)
        continue
      }
      if (delta !== 0 && block >= oldEnd) {
        touched = true
        const shifted = block + delta
        for (const id of ids) {
          const m = marks.get(id)
          if (m) m.path = [shifted, ...m.path.slice(1)]
        }
        nextByBlock.set(shifted, ids)
      } else {
        nextByBlock.set(block, ids)
      }
    }
    marksByBlock.clear()
    for (const [b, ids] of nextByBlock) marksByBlock.set(b, ids)

    if (waiting) {
      if (waiting.block >= first && waiting.block < oldEnd) {
        waiting = null
      } else if (delta !== 0 && waiting.block >= oldEnd) {
        waiting.block += delta
        waiting.path = [waiting.block, ...waiting.path.slice(1)]
        waiting.pathKey = waiting.path.join('.')
      }
    }
    return touched
  }

  const commitPatch = (
    from: number,
    oldEnd: number,
    delta: number,
    removeIds: string[],
    added: [string, SpellingMark][],
  ): boolean => {
    try {
      engine.run({
        cmd: 'patchMarks',
        set: SPELLING,
        from,
        oldEnd,
        delta,
        removeIds,
        marks: added.map(([id, m]) => [id, m.path, m.start, m.end]),
      })
      return true
    } catch {
      // The document closed while the checker answered, or the command failed.
      if (!stopped) forceFull = true
      return false
    }
  }

  /** Checks a slice of paragraphs and commits their marks for `[first, oldEnd)` with `delta`.
   * Returns `{ ok, stoppedAtBlock }` where `stoppedAtBlock` is set if a non-evicting sweep hit `MAX_MARKS` mid-chunk. */
  const checkSlice = async (
    revision: number,
    paragraphs: [number[], string][],
    first: number,
    oldEnd: number,
    delta: number,
    allowEvict: boolean,
    ackAfter: boolean,
  ): Promise<{ ok: boolean; stoppedAtBlock: number | null; evictedBlocks: number[] }> => {
    const epoch = spellingEpoch
    const found = paragraphs.map(([, text]) => wordsIn(text))
    const allWords: string[] = []
    for (const ws of found) {
      for (const w of ws) allWords.push(w.word)
    }
    const bad = allWords.length ? await misspelled(allWords) : new Set<string>()
    if (stopped) return { ok: false, stoppedAtBlock: null, evictedBlocks: [] }
    if (engine.revision !== revision || spellingEpoch !== epoch) return { ok: false, stoppedAtBlock: null, evictedBlocks: [] }

    const anyBad = bad.size > 0
    const at = anyBad || waiting ? readCaret() : null
    const touched = shiftLocalMarks(first, oldEnd, delta)
    const evicted: string[] = []
    const evictedBlocks: number[] = []
    const addedMap = new Map<string, SpellingMark>()
    let stoppedAtBlock: number | null = null

    // Reconcile any pre-existing waiting word BEFORE scanning the dirty slice so a new waiting
    // typo at the moved caret cannot overwrite an older waiting typo before it is revealed.
    if (waiting && (!at || at.path !== waiting.pathKey || at.offset < waiting.start || at.offset > waiting.end)) {
      const w = waiting
      waiting = null
      lastCaretTuple = undefined
      addMark({ path: w.path, start: w.start, end: w.end, word: w.word }, true, evicted, evictedBlocks, addedMap)
    }

    if (anyBad) {
      for (let i = 0; i < paragraphs.length; i++) {
        const path = paragraphs[i][0]
        const key = path.join('.')
        for (const w of found[i]) {
          if (!bad.has(w.word)) continue
          if (at && at.path === key && at.offset === w.end) {
            waiting = { block: path[0] ?? 0, path, pathKey: key, start: w.start, end: w.end, word: w.word }
            lastCaretTuple = engine.overlay.caret
            continue
          }
          const entry = addMark({ path, start: w.start, end: w.end, word: w.word }, allowEvict, evicted, evictedBlocks, addedMap)
          if (!entry && !allowEvict) {
            stoppedAtBlock = path[0] ?? first
            break
          }
        }
        if (stoppedAtBlock !== null) break
      }
    }

    const added = [...addedMap]
    if (touched || evicted.length > 0 || added.length > 0) {
      if (!commitPatch(first, oldEnd, delta, evicted, added)) {
        return { ok: false, stoppedAtBlock: null, evictedBlocks: [] }
      }
    }

    if (ackAfter) {
      try {
        engine.doc.ackSpellDelta()
      } catch {
        return { ok: false, stoppedAtBlock: null, evictedBlocks: [] }
      }
    }
    checkedRevision = revision
    return { ok: true, stoppedAtBlock, evictedBlocks }
  }

  const scheduleIdle = () => {
    if (stopped || idleHandle || timer || inFlight || rerunDelay !== null || pendingRanges.length === 0 || marks.size >= MAX_MARKS) return
    const run = () => {
      idleHandle = 0
      idleIsRic = false
      void runWork()
    }
    if (typeof window.requestIdleCallback === 'function') {
      idleIsRic = true
      idleHandle = window.requestIdleCallback(run, { timeout: 250 })
    } else {
      idleIsRic = false
      idleHandle = window.setTimeout(run, 16)
    }
  }

  const popNextChunk = (): [number, number] | null => {
    while (pendingRanges.length > 0) {
      const head = pendingRanges[0]
      if (head[0] >= head[1]) {
        pendingRanges.shift()
        continue
      }
      const lo = head[0]
      const hi = Math.min(head[1], lo + IDLE_CHUNK_BLOCKS)
      if (hi >= head[1]) pendingRanges.shift()
      else head[0] = hi
      return [lo, hi]
    }
    return null
  }

  const runWork = async () => {
    if (stopped) return
    if (inFlight) {
      rerunDelay = rerunDelay === null ? 0 : Math.min(rerunDelay, 0)
      return
    }
    inFlight = true
    try {
      const revision = engine.revision
      let delta: SpellDelta
      try {
        delta = JSON.parse(engine.doc.spellDelta()) as SpellDelta
      } catch {
        return
      }

      if (forceFull || delta.kind === 'full') {
        const wasForced = forceFull
        forceFull = false
        cancelIdle()
        const hadMarks = marks.size > 0
        marks.clear()
        marksByBlock.clear()
        waiting = null
        lastCaretTuple = undefined
        let visRange: [number, number] | null = null
        try {
          const curPage = Math.max(0, engine.visiblePage - 1)
          const raw = engine.doc.pageBlockRange(Math.max(0, curPage - 1), curPage + 1)
          visRange = JSON.parse(raw) as [number, number] | null
        } catch {
          visRange = null
        }
        pendingRanges = prioritizeBlockRanges(delta.blockCount, visRange)
        try {
          if (hadMarks || wasForced) engine.run({ cmd: 'setMarks', set: SPELLING, marks: [] })
          engine.doc.ackSpellDelta()
        } catch {
          return
        }
        checkedRevision = revision

        // Check the visible viewport chunk immediately so red squiggles appear on screen right away.
        const firstChunk = popNextChunk()
        if (firstChunk) {
          let paras: [number[], string][]
          try {
            paras = JSON.parse(engine.doc.paragraphsInRange(firstChunk[0], firstChunk[1])) as [number[], string][]
          } catch {
            return
          }
          const { ok, stoppedAtBlock } = await checkSlice(revision, paras, firstChunk[0], firstChunk[1], 0, false, false)
          if (!ok) {
            if (!stopped) {
              pendingRanges.unshift(firstChunk)
              schedule(engine.revision !== revision ? 400 : 0)
            }
            return
          }
          // Pause (don't drop) the unprocessed tail of this chunk when the cap is reached.
        if (stoppedAtBlock !== null && stoppedAtBlock < firstChunk[1]) {
            pendingRanges.unshift([stoppedAtBlock, firstChunk[1]])
          }
        }
        return
      }

      if (delta.kind === 'blocks') {
        cancelIdle()
        const { ok, evictedBlocks } = await checkSlice(revision, delta.paragraphs, delta.first, delta.oldEnd, delta.delta, true, true)
        if (!ok) {
          if (!stopped) schedule(engine.revision !== revision ? 400 : 0)
          return
        }
        pendingRanges = shiftPendingRanges(pendingRanges, delta.first, delta.oldEnd, delta.delta)
        for (const b of evictedBlocks) enqueueBlockRange(b, b + 1)
        return
      }

      // delta.kind === 'clean': drain one idle chunk from pendingRanges if slots are open.
      checkedRevision = revision
      if (marks.size >= MAX_MARKS) return
      const chunk = popNextChunk()
      if (!chunk) return
      let paras: [number[], string][]
      try {
        paras = JSON.parse(engine.doc.paragraphsInRange(chunk[0], chunk[1])) as [number[], string][]
      } catch {
        return
      }
      const { ok, stoppedAtBlock, evictedBlocks } = await checkSlice(revision, paras, chunk[0], chunk[1], 0, false, false)
      if (!ok) {
        if (!stopped) {
          pendingRanges.unshift(chunk)
          schedule(engine.revision !== revision ? 400 : 0)
        }
        return
      }
      for (const b of evictedBlocks) enqueueBlockRange(b, b + 1)
      if (stoppedAtBlock !== null && stoppedAtBlock < chunk[1]) {
        pendingRanges.unshift([stoppedAtBlock, chunk[1]])
      }
    } finally {
      inFlight = false
      if (!stopped) {
        if (rerunDelay !== null) {
          const nextDelay = rerunDelay
          rerunDelay = null
          schedule(nextDelay)
        } else if (engine.revision === checkedRevision) {
          scheduleIdle()
        }
      }
    }
  }

  function schedule(delay = 400) {
    window.clearTimeout(timer)
    timer = 0
    // Never let a previously queued idle callback bypass a typing debounce.
    cancelIdle()
    scheduledRevision = engine.revision
    if (inFlight) {
      rerunDelay = rerunDelay === null ? delay : Math.min(rerunDelay, delay)
      return
    }
    timer = window.setTimeout(() => {
      timer = 0
      void runWork()
    }, delay)
  }

  const revealWaiting = () => {
    const w = waiting
    if (!w) return
    waiting = null
    lastCaretTuple = undefined
    const evicted: string[] = []
    const evictedBlocks: number[] = []
    const entry = addMark({ path: w.path, start: w.start, end: w.end, word: w.word }, true, evicted, evictedBlocks)
    if (entry || evicted.length > 0) {
      commitPatch(0, 0, 0, evicted, entry ? [entry] : [])
    }
    for (const b of evictedBlocks) enqueueBlockRange(b, b + 1)
  }

  const stopEngine = engine.subscribe(() => {
    if (stopped) return
    if (engine.revision !== checkedRevision) {
      // Only reset the debounce timer when the document revision actually advanced,
      // not on overlay-only ticks (comments/find highlights or caret moves).
      if (engine.revision !== scheduledRevision) schedule()
      return
    }
    if (waiting) {
      // Skip WASM selection() when the caret geometry did not move and we're still in body text.
      if (
        !engine.state.hasSelection &&
        engine.state.headerFooter === null &&
        engine.state.note === null &&
        sameCaretTuple(engine.overlay.caret, lastCaretTuple)
      ) {
        return
      }
      lastCaretTuple = engine.overlay.caret
      const at = readCaret()
      if (!at || at.path !== waiting.pathKey || at.offset < waiting.start || at.offset > waiting.end) {
        revealWaiting()
      }
    }
  })

  const stopChanges = onSpellingChanged((word) => {
    if (stopped) return
    spellingEpoch++
    if (word && marks.size < MAX_MARKS) {
      if (waiting?.word === word) {
        waiting = null
        lastCaretTuple = undefined
      }
      const removeIds: string[] = []
      for (const [block, ids] of marksByBlock) {
        let kept: string[] | null = null
        for (const id of ids) {
          const m = marks.get(id)
          if (m && m.word === word) {
            removeIds.push(id)
            marks.delete(id)
          } else {
            if (!kept) kept = []
            kept.push(id)
          }
        }
        if (kept) marksByBlock.set(block, kept)
        else marksByBlock.delete(block)
      }
      if (removeIds.length > 0) {
        commitPatch(0, 0, 0, removeIds, [])
      }
      if (marks.size < MAX_MARKS && pendingRanges.length > 0) scheduleIdle()
      return
    }
    forceFull = true
    schedule(0)
  })

  schedule(0)
  return () => {
    stopped = true
    window.clearTimeout(timer)
    cancelIdle()
    stopEngine()
    stopChanges()
  }
}

/** The underlined word at a point on the screen, if any. */
export function spellingAt(engine: WordEngine, clientX: number, clientY: number): SpellingMark | null {
  const at = engine.pagePoint?.(clientX, clientY)
  const marks = spellingMarks.get(engine)
  if (!at || !marks) return null
  for (const [page, x, y, w, h, set, id] of engine.marksOnPage(at.page)) {
    if (set !== SPELLING || page !== at.page || at.x < x || at.x > x + w || at.y < y || at.y > y + h) continue
    return marks.get(id) ?? null
  }
  return null
}
