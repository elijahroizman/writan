// Warms up the document engine while the app is idle: compiles the WebAssembly of the formats
// someone is likely to open and loads the fonts nearly every Office document uses, so opening the
// first one doesn't wait for them.

import { isLinux } from '../lib/platform'
import { host, preloadFonts } from './host'
import { holdEngine, loadEngine, type EngineKind } from './load'

// Carlito and Caladea stand in for Calibri and Cambria everywhere. The Liberation fonts only
// matter where Arial and Times New Roman are missing (usually Linux); macOS and Windows have them.
export const BASE_FONTS = isLinux ? ['"Carlito"', '"Caladea"', '"Liberation Sans"', '"Liberation Serif"'] : ['"Carlito"', '"Caladea"']

const yieldStep = () => new Promise<void>((r) => globalThis.setTimeout(r, 0))

/** Warms up each of `kinds` in turn, yielding between them so the app stays responsive. */
export async function preloadEngine(kinds: readonly EngineKind[], shouldContinue: () => boolean = () => true) {
  for (const kind of new Set(kinds)) {
    if (!shouldContinue()) break
    const release = holdEngine(kind)
    try {
      await WARM_UPS[kind]()
    } finally {
      release()
    }
    await yieldStep()
  }
}

// A small document through reading, layout, drawing, editing and saving: the browser compiles
// WebAssembly functions the first time they run, so the first real document doesn't pay for it.
const WARM_UPS: Record<EngineKind, () => Promise<void>> = {
  async word() {
    const engine = await loadEngine('word')
    await yieldStep()
    await preloadFonts(BASE_FONTS)
    await yieldStep()
    const doc = new engine.WordDoc(new Uint8Array(), host)
    try {
      doc.layout()
      await yieldStep()
      doc.command(JSON.stringify({ cmd: 'insertText', text: 'Warm up the engine.' }))
      doc.command(JSON.stringify({ cmd: 'enter' }))
      doc.layout()
      await yieldStep()
      doc.paint(0, true)
      doc.overlay()
      doc.state()
      await yieldStep()
      doc.save()
    } finally {
      doc.free()
    }
  },
  async slides() {
    const engine = await loadEngine('slides')
    await yieldStep()
    await preloadFonts(BASE_FONTS)
    await yieldStep()
    const doc = new engine.SlidesDoc(new Uint8Array(), host)
    try {
      doc.slides()
      doc.paint(0)
      await yieldStep()
      doc.state()
      await yieldStep()
      doc.save()
    } finally {
      doc.free()
    }
  },
  async sheets() {
    const engine = await loadEngine('sheets')
    await yieldStep()
    await preloadFonts(BASE_FONTS)
    await yieldStep()
    const doc = new engine.SheetsDoc(new Uint8Array(), 'Book.xlsx', host)
    try {
      doc.sheets()
      doc.grid(0)
      doc.paint(0, 0, 30, 0, 10)
      await yieldStep()
      doc.state()
      await yieldStep()
      doc.save()
    } finally {
      doc.free()
    }
  },
}

/** Loads the base Office fonts (Carlito/Caladea, plus Liberation on Linux) in parallel with WASM. */
export function preloadBaseFonts() {
  return preloadFonts(BASE_FONTS)
}

/**
 * Starts what opening an Office document waits for (its format's WebAssembly, the base fonts) at
 * the same moment as its editor's code, rather than after it. Both are shared and loaded once.
 */
export function startOfficeOpen(kind: EngineKind) {
  void loadEngine(kind).catch(() => {})
  void preloadBaseFonts()
}
