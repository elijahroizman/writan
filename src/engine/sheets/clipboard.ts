// What was last copied from a workbook here. The system clipboard holds the cells' formulas and
// formats in a type of its own, which a paste from the keyboard can read and one from a menu
// can't: there the page gets only the text, so the rest comes from here while the text is the same.

export interface SheetClipboard {
  text: string
  /** `ClipboardRange` in Rust, as JSON. */
  spreadsheet: string | null
}

/** The longest copy kept, in characters: a bigger one pastes from a menu as text. */
const MAX_KEPT = 4_000_000

let last: { from: object; data: SheetClipboard } | null = null

/** Keeps what was copied from a workbook until something else is, or the workbook closes. */
export function rememberCopy(from: object, data: SheetClipboard) {
  last = data.text.length + (data.spreadsheet?.length ?? 0) <= MAX_KEPT ? { from, data } : null
}

export function forgetCopy(from: object) {
  if (last?.from === from) last = null
}

/** The formulas and formats that go with `text`, if it was copied from a workbook here. */
export function copiedWith(text: string): string | null {
  const plain = (t: string) => t.replace(/\r\n?/g, '\n').replace(/\n$/, '')
  return last && plain(last.data.text) === plain(text) ? last.data.spreadsheet : null
}

/** What a paste from a menu puts in, or null if the clipboard is empty or the page can't read it. */
export async function readClipboard(): Promise<SheetClipboard | null> {
  try {
    const text = await navigator.clipboard.readText()
    return text ? { text, spreadsheet: copiedWith(text) } : null
  } catch {
    return last?.data ?? null
  }
}
