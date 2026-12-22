// The second file of Word's WebAssembly module: drawing that only some documents need, such as
// charts, shapes and equations (crates/office-word/src/view/on_demand.rs says what).
// scripts/engine.mjs takes it out of the module, so starting Writan doesn't download it. It runs in
// the module's own memory.
//
// Opening a document that needs it waits for it. When something that needs it comes in later (a
// paste, someone else's edit), a quiet box holds its place until it's here. The module checks
// before every call into it, so a file that can't be had never stops anyone editing or saving.

import wordOnDemandUrl from './wasm/office_word_on_demand.wasm?url'
import { zipEntries } from '../lib/zip'
import { compileWasm, engineCode, type Engines } from './load'

type WordModule = Engines['word']

/** The custom section that says which build a file is from (scripts/wasm-tools.mjs). */
const SPLIT_SECTION = 'writan-split'

/** How long opening a document waits for the file before it shows without. */
const OPEN_WAIT_MS = 8000
/** The waits between tries, the last one repeated. */
const RETRY_MS = [1000, 4000, 15_000, 60_000]

let compiled: Promise<WebAssembly.Module> | null = null

/** Fetches and compiles the file, once. A failed fetch is tried again next time. */
function compile(): Promise<WebAssembly.Module> {
  compiled ??= compileWasm(wordOnDemandUrl).catch((err: unknown) => {
    compiled = null
    throw err
  })
  return compiled
}

/**
 * Starts fetching the file for a document whose list of parts has a chart or a diagram, so it comes
 * while the engine starts and reads the rest. What else needs it, only reading tells.
 */
export function startOnDemand(bytes: Uint8Array) {
  if (zipEntries(bytes)?.some(({ name }) => /^word\/(charts|diagrams)\//.test(name))) void compile().catch(() => {})
}

const buildOf = (module: WebAssembly.Module) => {
  const [section] = WebAssembly.Module.customSections(module, SPLIT_SECTION)
  return section ? new Uint8Array(section).join() : null
}

/** Documents drawn without the file, each with what lays it out again. */
const waiting = new Set<() => void>()
let trying = false

/** Gives Word's module its second file unless it has it already. Fails if that can't be had. */
export async function loadOnDemand(engine: WordModule) {
  if (engine.hasOnDemand()) return
  const [second, own] = await Promise.all([compile(), engineCode('word')])
  if (buildOf(second) === null || buildOf(second) !== buildOf(own)) {
    // Its code would read the other build's memory wrongly.
    compiled = null
    throw new Error('The two files of the Word engine are from different builds.')
  }
  // All at once from here: a module that stops or crashes gets new memory (load.ts), and both
  // calls have to be to the same one.
  if (engine.hasOnDemand()) return
  new WebAssembly.Instance(second, { first: engine.initSync(undefined as never) as unknown as WebAssembly.ModuleImports })
  engine.onDemandArrived()
  // Done waiting before laying out again: a layout asks again if it has to.
  const readies = [...waiting]
  waiting.clear()
  for (const f of readies) f()
}

/** `loadOnDemand`, for opening a document: gives up waiting, and the document shows without it. */
export async function loadOnDemandToOpen(engine: WordModule) {
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<void>((done) => (timer = setTimeout(done, OPEN_WAIT_MS)))
  await Promise.race([loadOnDemand(engine).catch((err) => console.warn('[engine]', err)), late])
  clearTimeout(timer)
}

/**
 * Loads the file if something was drawn without it, then runs `ready` so the document is laid out
 * again. Keeps trying while a document waits. Each passes the same `ready` every time, and stops
 * waiting with `stopWaiting`.
 */
export function sendOnDemandIfWanted(engine: WordModule, ready: () => void) {
  if (!engine.onDemandWanted()) return
  waiting.add(ready)
  if (trying) return
  trying = true
  void (async () => {
    for (let tries = 0; waiting.size; tries++) {
      try {
        await loadOnDemand(engine)
        break
      } catch (err) {
        if (!tries) console.warn('[engine]', err)
        await retryAfter(RETRY_MS[Math.min(tries, RETRY_MS.length - 1)])
      }
    }
    trying = false
  })()
}

export function stopWaiting(ready: () => void) {
  waiting.delete(ready)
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
