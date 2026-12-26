// Which of the document engine's modules a document opens in: each Office format's editor has
// its own (built from crates/office-{word,slides,sheets}-wasm). Kept apart from load.ts so that
// knowing the kind doesn't load anything.

/** An Office editor's WebAssembly module: Word, PowerPoint, or Excel and CSV. */
export type EngineKind = 'word' | 'slides' | 'sheets'

const ENGINE_KINDS: Readonly<Record<string, EngineKind>> = {
  docx: 'word',
  docm: 'word',
  dotx: 'word',
  dotm: 'word',
  doc: 'word',
  rtf: 'word',
  odt: 'word',
  pptx: 'slides',
  ppt: 'slides',
  pptm: 'slides',
  ppsx: 'slides',
  ppsm: 'slides',
  potx: 'slides',
  potm: 'slides',
  odp: 'slides',
  xlsx: 'sheets',
  xlsm: 'sheets',
  xltx: 'sheets',
  xltm: 'sheets',
  xls: 'sheets',
  xlsb: 'sheets',
  ods: 'sheets',
  csv: 'sheets',
  tsv: 'sheets',
}

/** The module a document kind or file extension (`docx`, `ppt`, `tsv`…) opens in; null when it isn't Office. */
export function engineKindOf(kind: string): EngineKind | null {
  const key = kind.toLowerCase()
  return Object.hasOwn(ENGINE_KINDS, key) ? ENGINE_KINDS[key] : null
}
