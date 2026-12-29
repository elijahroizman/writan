// The second file of Word's, PowerPoint's and Excel's WebAssembly modules: drawing and rare
// editing that only some documents need, such as charts, shapes and equations (each format's
// `on_demand.rs` says what). scripts/engine.mjs takes it out of the module, so opening normal
// files doesn't download it. It runs in the module's own memory.
//
// Opening a document that needs it waits for it. When something that needs it comes in later (a
// paste, someone else's edit), a quiet box holds its place until it's here. The module checks
// before every call into it, so a file that can't be had never stops anyone editing or saving.

import wordOnDemandUrl from './wasm/office_word_on_demand.wasm?url'
import slidesOnDemandUrl from './wasm/office_slides_on_demand.wasm?url'
import sheetsOnDemandUrl from './wasm/office_sheets_on_demand.wasm?url'
import { zipEntries } from '../lib/zip'
import { compileWasm, engineCode, type Engines } from './load'

type SplitKind = 'word' | 'slides' | 'sheets'
type SplitModule = Engines[SplitKind]

/** The custom section that says which build a file is from (scripts/wasm-tools.mjs). */
const SPLIT_SECTION = 'writan-split'

/** How long opening a document waits for the file before it shows without. */
const OPEN_WAIT_MS = 8000
/** The waits between tries, the last one repeated. */
const RETRY_MS = [1000, 4000, 15_000, 60_000]

interface Second {
  url: string
  compiled: Promise<WebAssembly.Module> | null
  /** Documents drawn without the file, each with what lays it out again. */
  waiting: Set<() => void>
  trying: boolean
}

const second = (url: string): Second => ({ url, compiled: null, waiting: new Set(), trying: false })
const seconds: Record<SplitKind, Second> = {
  word: second(wordOnDemandUrl),
  slides: second(slidesOnDemandUrl),
  sheets: second(sheetsOnDemandUrl),
}

/** Fetches and compiles a format's file, once. A failed fetch is tried again next time. */
function compile(kind: SplitKind): Promise<WebAssembly.Module> {
  const own = seconds[kind]
  own.compiled ??= compileWasm(own.url).catch((err: unknown) => {
    own.compiled = null
    throw err
  })
  return own.compiled
}

/**
 * Starts fetching the split module for a document whose zip entries already show charts, diagrams,
 * comments, or embedded clips, so it downloads while the base engine starts and parses the rest.
 */
export function startOnDemand(bytes: Uint8Array, kind: 'word' | 'slides' = 'word') {
  const pattern =
    kind === 'slides'
      ? /^ppt\/(charts|diagrams|comments)\/|^ppt\/media\/.*\.(mp4|m4v|mov|webm|mp3|m4a|wav|ogg|wma|wmv|avi)$/i
      : /^word\/(charts|diagrams)\//
  if (zipEntries(bytes)?.some(({ name }) => pattern.test(name))) void compile(kind).catch(() => {})
}

const buildOf = (module: WebAssembly.Module) => {
  const [section] = WebAssembly.Module.customSections(module, SPLIT_SECTION)
  return section ? new Uint8Array(section).join() : null
}

/** Gives a format's module its second file unless it has it already. Fails if that can't be had. */
export async function loadOnDemand(kind: SplitKind, engine: SplitModule) {
  if (engine.hasOnDemand()) return
  const [code, own] = await Promise.all([compile(kind), engineCode(kind)])
  if (buildOf(code) === null || buildOf(code) !== buildOf(own)) {
    // Its code would read the other build's memory wrongly.
    seconds[kind].compiled = null
    throw new Error('The two files of the engine are from different builds.')
  }
  // All at once from here: a module that stops or crashes gets new memory (load.ts), and both
  // calls have to be to the same one.
  if (engine.hasOnDemand()) return
  new WebAssembly.Instance(code, { first: engine.initSync(undefined as never) as unknown as WebAssembly.ModuleImports })
  engine.onDemandArrived()
  // Done waiting before laying out again: a layout asks again if it has to.
  const readies = [...seconds[kind].waiting]
  seconds[kind].waiting.clear()
  for (const f of readies) f()
}

/** `loadOnDemand`, for opening a document: gives up waiting, and the document shows without it. */
export async function loadOnDemandToOpen(kind: SplitKind, engine: SplitModule) {
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<void>((done) => (timer = setTimeout(done, OPEN_WAIT_MS)))
  await Promise.race([loadOnDemand(kind, engine).catch((err) => console.warn('[engine]', err)), late])
  clearTimeout(timer)
}

/**
 * Loads the file if something was drawn without it, then runs `ready` so the document is laid out
 * again. Keeps trying while a document waits. Each passes the same `ready` every time, and stops
 * waiting with `stopWaiting`.
 */
export function sendOnDemandIfWanted(kind: SplitKind, engine: SplitModule, ready: () => void) {
  if (!engine.onDemandWanted()) return
  const own = seconds[kind]
  own.waiting.add(ready)
  if (own.trying) return
  own.trying = true
  void (async () => {
    for (let tries = 0; own.waiting.size; tries++) {
      try {
        await loadOnDemand(kind, engine)
        break
      } catch (err) {
        if (!tries) console.warn('[engine]', err)
        await retryAfter(RETRY_MS[Math.min(tries, RETRY_MS.length - 1)])
      }
    }
    own.trying = false
  })()
}

export function stopWaiting(kind: SplitKind, ready: () => void) {
  seconds[kind].waiting.delete(ready)
}

/** Waits `ms`, or until the computer is back online. */
function retryAfter(ms: number) {
  return new Promise<void>((done) => {
    const go = () => {
      clearTimeout(timer)
      globalThis.removeEventListener?.('online', go)
      done()
    }
    const timer = setTimeout(go, ms)
    globalThis.addEventListener?.('online', go)
  })
}
