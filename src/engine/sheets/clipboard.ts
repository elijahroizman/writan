// What was last copied from a workbook here. The system clipboard holds the cells' formulas and
// formats in a type of its own, which a paste from the keyboard can read and one from a menu
// can't: there the page gets only the text, so the rest comes from here while it's sure to be the
// same copy.

export interface SheetClipboard {
  text: string
  /** `ClipboardRange` in Rust, as JSON. */
  spreadsheet: string | null
}

/** The longest copy kept, in characters: a bigger one pastes from a menu as text. */
const MAX_KEPT = 4_000_000

/** `sure` until the window loses focus, after which another app may have copied something. */
let last: { from: object; data: SheetClipboard; sure: boolean } | null = null

window.addEventListener('blur', () => {
  if (last) last.sure = false
})
// Anything else copied here. The grid's own copies come after, and set it again.
for (const type of ['copy', 'cut']) window.addEventListener(type, () => (last = null), true)

/** Keeps what was copied from a workbook until something else is, or the workbook closes. */
export function rememberCopy(from: object, data: SheetClipboard) {
  last = data.text.length + (data.spreadsheet?.length ?? 0) <= MAX_KEPT ? { from, data, sure: true } : null
}

export function forgetCopy(from: object) {
  if (last?.from === from) last = null
  if (cut?.from === from) cut = null
}

/** A workbook cells were cut from, and the cut's id, which is in what was copied. */
let cut: { from: Cuttable; id: string } | null = null
interface Cuttable {
  run(cmd: { cmd: 'cutWent'; moveId: string }): unknown
}

export function rememberCut(from: Cuttable, id: string) {
  cut = { from, id }
}

/** Cut cells pasted in another workbook take their links and comments away from where they were. */
export function pastedIn(into: object, spreadsheet: string | null) {
  if (!cut || cut.from === into || !spreadsheet?.includes(cut.id)) return
  cut.from.run({ cmd: 'cutWent', moveId: cut.id })
  cut = null
}

/** The formulas and formats that go with `text`, if it's surely what was copied from a workbook
 * here. Once another app may have copied, the same text isn't enough to tell. */
export function copiedWith(text: string, sure = last?.sure): string | null {
  const plain = (t: string) => t.replace(/\r\n?/g, '\n').replace(/\n$/, '')
  return last && sure && plain(last.data.text) === plain(text) ? last.data.spreadsheet : null
}

/** What a paste from a menu puts in: null for an empty clipboard, `unreadable` when the page isn't
 * let read it and it may hold something copied elsewhere. */
export async function readClipboard(): Promise<SheetClipboard | null | 'unreadable'> {
  // Asking for permission can itself take the focus.
  const sure = last?.sure
  try {
    const text = await navigator.clipboard.readText()
    return text ? { text, spreadsheet: copiedWith(text, sure) } : null
  } catch {
    return last && sure ? last.data : 'unreadable'
  }
}
