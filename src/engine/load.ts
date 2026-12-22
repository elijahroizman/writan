// Loads the document engine's WebAssembly, the first time a document of each format opens. Each
// Office format's editor has its own module (crates/office-word-wasm, office-slides-wasm and
// office-sheets-wasm, built by scripts/engine.mjs), and its own chunk of glue code: opening a
// Word document doesn't fetch or compile PowerPoint's or Excel's code.
//
// A module's memory only grows: after a large document it stays that size. So each runs only
// while something holds it (holdEngine). Once nothing has held a format's module for
// ENGINE_IDLE_MS, its instance and memory are dropped for a fresh one started from the compiled
// code, which stays loaded so the next document of that format opens as fast as before.
// The browser then has to collect the old memory, which it won't do by itself (collectMemory).

import { noteEngineStarted } from '../lib/analytics/documents'
import type { EngineKind } from './kind'
import wordWasmUrl from './wasm/office_word_wasm_bg.wasm?url'
import slidesWasmUrl from './wasm/office_slides_wasm_bg.wasm?url'
import sheetsWasmUrl from './wasm/office_sheets_wasm_bg.wasm?url'

export { engineKindOf, type EngineKind } from './kind'

/** Each format's module, as its glue code exports it. */
export interface Engines {
  word: typeof import('./wasm/office_word_wasm')
  slides: typeof import('./wasm/office_slides_wasm')
  sheets: typeof import('./wasm/office_sheets_wasm')
}

export type Engine<K extends EngineKind = EngineKind> = Engines[K]

export const ENGINE_IDLE_MS = 30_000

/** Build-time URLs for each format's .wasm asset (strings only; nothing is fetched until loadEngine). */
const WASM_URLS: Record<EngineKind, string> = {
  word: wordWasmUrl,
  slides: slidesWasmUrl,
  sheets: sheetsWasmUrl,
}

/** Each format's JS glue, dynamically imported so opening one format never loads another's code. */
const GLUE_IMPORTS: { [K in EngineKind]: () => Promise<Engines[K]> } = {
  word: () => import('./wasm/office_word_wasm'),
  slides: () => import('./wasm/office_slides_wasm'),
  sheets: () => import('./wasm/office_sheets_wasm'),
}

interface EngineState<K extends EngineKind> {
  ready: Promise<Engines[K]> | null
  /** The module once it has started: what an idle reset resets. */
  loaded: Engines[K] | null
  holders: number
  idleTimer: ReturnType<typeof setTimeout> | undefined
}

const newState = <K extends EngineKind>(): EngineState<K> => ({ ready: null, loaded: null, holders: 0, idleTimer: undefined })
const states: { [K in EngineKind]: EngineState<K> } = { word: newState(), slides: newState(), sheets: newState() }

async function compileWasm(url: string): Promise<WebAssembly.Module> {
  if (typeof WebAssembly.compileStreaming === 'function') {
    try {
      return await WebAssembly.compileStreaming(fetch(url))
    } catch (err) {
      // Only fall back when the server served the wrong MIME type; rethrow network/abort errors
      // so loadEngine clears state.ready and retries cleanly without making a duplicate request.
      if (!(err instanceof TypeError) || !/MIME|content-type/i.test(err.message)) throw err
    }
  }
  const res = await fetch(url)
  if (!res.ok) throw new Error(`failed to fetch Wasm: ${res.status} ${res.statusText} fetching '${url}'`)
  return await WebAssembly.compile(await res.arrayBuffer())
}

/** Fetches, compiles and starts a format's module, once. */
export function loadEngine<K extends EngineKind>(kind: K): Promise<Engines[K]> {
  const state: EngineState<K> = states[kind]
  if (!state.ready) {
    noteEngineStarted(kind)
    // Stream-compile the .wasm on a background thread immediately in parallel with loading the JS
    // glue chunk, so compilation finishes before or alongside the glue rather than starting after it.
    const wasmModule = compileWasm(WASM_URLS[kind])
    // Prevent an unhandled rejection if fetch/compile fails before GLUE_IMPORTS settles;
    // engine.default() still observes the rejection and clears state.ready below.
    wasmModule.catch(() => {})
    state.ready = GLUE_IMPORTS[kind]()
      .then(async (engine) => {
        await engine.default({ module_or_path: wasmModule })
        state.loaded = engine
        return engine
      })
      .catch((err) => {
        if (!state.loaded) state.ready = null
        throw err
      })
  }
  return state.ready
}

/**
 * Keeps a format's module and its memory while a document (or a one-off call) uses it. Take it
 * before the module creates anything and call the result once that's freed; calling it again
 * does nothing.
 */
export function holdEngine(kind: EngineKind): () => void {
  const state = states[kind]
  state.holders++
  clearTimeout(state.idleTimer)
  let held = true
  return () => {
    if (!held) return
    held = false
    if (--state.holders === 0) state.idleTimer = setTimeout(() => void stopEngine(kind), ENGINE_IDLE_MS)
  }
}

async function stopEngine(kind: EngineKind) {
  const state = states[kind]
  if (!state.loaded) return
  // Once an instance runs, this only returns its exports.
  const { memory } = await state.loaded.default()
  if (state.holders) return
  // Every document of this format is freed, so nothing points into the old memory. A stale
  // object would throw instead of reading the new instance (the reset function checks which
  // instance made it).
  state.loaded.__wbg_reset_state()
  const old = { collected: false }
  oldMemories.register(memory, old)
  void collectMemory(old)
}

/** Notes when a stopped engine's memory is gone. Asking a WeakRef would keep it: reading one while
 * the browser is collecting spares what it points to. */
const oldMemories = new FinalizationRegistry<{ collected: boolean }>((old) => {
  old.collected = true
})

/**
 * Has the browser collect a stopped engine's memory. A large workbook's can be over a gigabyte,
 * but the browser only sees one small unused object and an idle page, so WebKit and Chromium both
 * keep it until something else needs a full collection. There is no way to ask for one, so this
 * does what each takes as a reason to: WebKit collects when several WebAssembly memories exist,
 * and Chromium when the page has made large buffers. Nothing touches either, so they take
 * address space and no real memory.
 */
async function collectMemory(old: { collected: boolean }) {
  for (let tries = 0; tries < 5; tries++) {
    // A collection takes a few seconds on an idle page.
    await new Promise((done) => setTimeout(done, tries ? 5000 : 100))
    if (old.collected) return
    try {
      // Not a plain loop: the minifier drops an ArrayBuffer nothing uses.
      Array.from({ length: 4 }, () => new WebAssembly.Memory({ initial: 1 }))
      Array.from({ length: 4 }, () => new ArrayBuffer(64 << 20))
    } catch {
      // No room for them: the browser has just collected all it could.
    }
  }
}

const KINDS = { word: ['word/', 'a Word document', '.docx'], slides: ['ppt/', 'a PowerPoint presentation', '.pptx'], sheets: ['xl/', 'an Excel workbook', '.xlsx'] } as const
type OfficeKind = keyof typeof KINDS

/**
 * Refuse an Office file whose contents are another kind than its editor expects (a Word document
 * renamed .pptx), instead of showing it as an empty deck that a save would write over. Reads only
 * the zip's list of names; damaged files are left for the editor to report.
 */
export function expectKind(bytes: Uint8Array | null, expected: OfficeKind) {
  if (bytes && bytes.length === 0) throw new Error('This file is empty. It does not contain an Office document.')
  if (bytes && isEncrypted(bytes)) throw new Error('This file is protected with a password. Writan can’t open password-protected Office files yet.')
  const kind = bytes && officeKind(bytes)
  if (!kind || kind === expected) return
  throw new Error(`This file is ${KINDS[kind][1]}, not ${KINDS[expected][1]}. Rename it to end in ${KINDS[kind][2]} to open it.`)
}

/** A password-protected Office file: a compound file holding an EncryptedPackage stream. */
function isEncrypted(bytes: Uint8Array) {
  if (bytes.length < 512 || bytes[0] !== 0xd0 || bytes[1] !== 0xcf || bytes[2] !== 0x11 || bytes[3] !== 0xe0) return false
  const name = [...'EncryptedPackage'].flatMap((c) => [c.charCodeAt(0), 0])
  for (let i = bytes.indexOf(name[0]); i >= 0; i = bytes.indexOf(name[0], i + 1)) {
    if (name.every((b, j) => bytes[i + j] === b)) return true
  }
  return false
}

/** Which Office kind a zip holds, from its top folders (word/, ppt/ or xl/); null if unsure. */
function officeKind(bytes: Uint8Array): OfficeKind | null {
  if (bytes.length < 22 || bytes[0] !== 0x50 || bytes[1] !== 0x4b) return null
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  // The end-of-central-directory record: the last 22 bytes, before a comment of up to 64 KB.
  let end = -1
  for (let i = bytes.length - 22; i >= Math.max(0, bytes.length - 22 - 0xffff); i--) {
    if (view.getUint32(i, true) === 0x06054b50) {
      end = i
      break
    }
  }
  if (end < 0) return null
  const found = new Set<OfficeKind>()
  let at = view.getUint32(end + 16, true)
  const decoder = new TextDecoder()
  for (let n = view.getUint16(end + 10, true); n > 0 && at + 46 <= bytes.length; n--) {
    if (view.getUint32(at, true) !== 0x02014b50) return null
    const nameLength = view.getUint16(at + 28, true)
    const name = decoder.decode(bytes.subarray(at + 46, at + 46 + nameLength)).replace(/^\//, '')
    for (const kind of Object.keys(KINDS) as OfficeKind[]) if (name.startsWith(KINDS[kind][0])) found.add(kind)
    at += 46 + nameLength + view.getUint16(at + 30, true) + view.getUint16(at + 32, true)
  }
  return found.size === 1 ? [...found][0] : null
}

const noTimer = (_label: string) => {}

/** Phase timings for opening, logged when localStorage `workspace.engineTiming` is set. */
export function timer(): (label: string) => void {
  let on = false
  try {
    on = !!globalThis.localStorage?.getItem('workspace.engineTiming')
  } catch {
    // Storage can be blocked; timing just stays off.
  }
  if (!on) return noTimer
  let last = performance.now()
  return (label) => {
    const now = performance.now()
    console.info(`[engine] ${label}: ${(now - last).toFixed(1)} ms`)
    last = now
  }
}
