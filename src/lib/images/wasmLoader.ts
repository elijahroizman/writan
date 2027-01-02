// Lazy loader for the Rust/WASM TIFF and Windows metafile (EMF/WMF) decoder
// (crates/office-images-wasm, built by scripts/engine.mjs into src/lib/images/wasm).
//
// Like the document engine modules (src/engine/load.ts), WebAssembly memory never shrinks on its
// own, so an idle instance is reset after IDLE_MS while keeping the compiled module ready for
// instant re-instantiation.

import wasmUrl from './wasm/office_images_wasm_bg.wasm?url'

type ImagesWasm = typeof import('./wasm/office_images_wasm')

const IDLE_MS = 15_000

let ready: Promise<ImagesWasm> | null = null
let loaded: ImagesWasm | null = null
let inFlight = 0
let use = 0
let idleTimer: ReturnType<typeof setTimeout> | undefined

async function compileWasm(url: string): Promise<WebAssembly.Module> {
  if (typeof WebAssembly.compileStreaming === 'function') {
    try {
      return await WebAssembly.compileStreaming(fetch(url))
    } catch (err) {
      if (!(err instanceof TypeError) || !/MIME|content-type/i.test(err.message)) throw err
    }
  }
  const res = await fetch(url)
  if (!res.ok) throw new Error(`failed to fetch Wasm: ${res.status} ${res.statusText} fetching '${url}'`)
  return await WebAssembly.compile(await res.arrayBuffer())
}

/** Fetches, compiles, and initializes the images WASM module once. */
export function loadImagesWasm(): Promise<ImagesWasm> {
  if (!ready) {
    const wasmModule = compileWasm(wasmUrl)
    wasmModule.catch(() => {})
    ready = import('./wasm/office_images_wasm')
      .then(async (mod) => {
        await mod.default({ module_or_path: wasmModule })
        loaded = mod
        return mod
      })
      .catch((err) => {
        if (!loaded) ready = null
        throw err
      })
  }
  return ready
}

async function withWasm<T>(fn: (mod: ImagesWasm) => T): Promise<T> {
  const mod = await loadImagesWasm()
  clearTimeout(idleTimer)
  inFlight++
  use++
  try {
    return fn(mod)
  } finally {
    if (--inFlight === 0) {
      const at = use
      idleTimer = setTimeout(() => {
        if (inFlight === 0 && use === at && loaded) {
          void loaded.__wbg_reset_state_async(() => inFlight === 0 && use === at)
        }
      }, IDLE_MS)
    }
  }
}

/**
 * Decodes the first image page of a TIFF into upright straight-alpha RGBA8 pixels.
 * When `maxSize` is set, Rust downsamples larger images before returning pixels to JavaScript.
 */
export async function decodeTiffWasm(
  bytes: Uint8Array,
  maxSize?: number,
): Promise<{ data: Uint8ClampedArray<ArrayBuffer>; width: number; height: number }> {
  return await withWasm((mod) => {
    const packed = mod.decodeTiff(bytes, maxSize && maxSize > 0 ? Math.round(maxSize) : undefined)
    if (packed.byteLength < 8) throw new Error('This TIFF file has no picture in it.')
    const view = new DataView(packed.buffer, packed.byteOffset + packed.byteLength - 8, 8)
    const width = view.getUint32(0, true)
    const height = view.getUint32(4, true)
    const data = new Uint8ClampedArray(packed.buffer as ArrayBuffer, packed.byteOffset, width * height * 4)
    return { data, width, height }
  })
}

/**
 * Decodes the first image page of a TIFF directly into PNG bytes without round-tripping pixels
 * through a canvas.
 */
export async function decodeTiffToPngWasm(
  bytes: Uint8Array,
): Promise<{ bytes: Uint8Array<ArrayBuffer>; width: number; height: number }> {
  return await withWasm((mod) => {
    const packed = mod.decodeTiffToPng(bytes)
    if (packed.byteLength < 8) throw new Error('This TIFF file has no picture in it.')
    const payloadLen = packed.byteLength - 8
    const view = new DataView(packed.buffer, packed.byteOffset + payloadLen, 8)
    const width = view.getUint32(0, true)
    const height = view.getUint32(4, true)
    const out = new Uint8Array(packed.buffer as ArrayBuffer, packed.byteOffset, payloadLen)
    return { bytes: out, width, height }
  })
}

/**
 * Converts a Windows metafile (EMF, EMF+, WMF, EMZ, or WMZ) into self-contained SVG markup.
 * Returns null if the bytes are not a readable metafile.
 */
export async function convertMetafileWasm(
  bytes: Uint8Array,
): Promise<{ svg: Uint8Array<ArrayBuffer>; width: number; height: number } | null> {
  try {
    return await withWasm((mod) => {
      const packed = mod.convertMetafileToSvg(bytes)
      if (packed.byteLength < 8) return null
      const payloadLen = packed.byteLength - 8
      const view = new DataView(packed.buffer, packed.byteOffset + payloadLen, 8)
      const width = view.getUint32(0, true)
      const height = view.getUint32(4, true)
      const svg = new Uint8Array(packed.buffer as ArrayBuffer, packed.byteOffset, payloadLen)
      return { svg, width, height }
    })
  } catch {
    return null
  }
}
