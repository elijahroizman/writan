// The converters for older Office formats and other apps' live in WebAssembly modules of their own:
// nearly every document is already in a current format, so the editors' engines don't carry them.

import initImport, { importDocument } from '../ppt/wasm/office_import_wasm'
import importUrl from '../ppt/wasm/office_import_wasm_bg.wasm?url'
import initPpt, { convertLegacyPpt } from '../ppt/wasm/office_ppt_wasm'
import pptUrl from '../ppt/wasm/office_ppt_wasm_bg.wasm?url'
import type { OldFormat } from './format'

let ppt: Promise<unknown> | null = null
let others: Promise<unknown> | null = null

/** Converts a file to `.docx`, `.xlsx` or `.pptx` bytes. */
export async function toCurrentFormat(bytes: Uint8Array, format: OldFormat): Promise<Uint8Array> {
  if (format === 'ppt') {
    await (ppt ??= initPpt({ module_or_path: pptUrl }))
    return convertLegacyPpt(bytes)
  }
  await (others ??= initImport({ module_or_path: importUrl }))
  return importDocument(bytes, format)
}
