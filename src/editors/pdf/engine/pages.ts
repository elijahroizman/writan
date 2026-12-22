// PDFium takes a deleted page out of the page tree, and nothing else: its bookmarks still point at
// it, so they lead nowhere, its form fields stay in the form with their answers, and the page
// labels (numbers like "iv" or "A-3") stay where they were by position, so every page after it
// shows the next page's label. pagesRemoved fixes that in the file a save writes; the open
// document isn't changed, so undo still has everything to put back.

import { decodeString, drop, entries, get, parse, put, refOf, rewrite, type Text } from './relink.ts'

type Parsed = ReturnType<typeof parse>

const EMPTY: Text = { text: '<<>>', mask: '<<>>' }
const WIDGET = /\/Subtype\s*\/Widget(?![^\s/<>[\](){}%])/
const text = (s: string): Text => ({ text: s, mask: s })
const copy = (t: Text): Text => ({ text: t.text, mask: t.mask })
const ref = (p: Parsed, num: number) => `${num} ${p.byNum.get(num)?.gen ?? 0} R`
const MAX_DEPTH = 64
/** Outlines and field trees longer than this are left alone rather than walked on every save. */
const MAX_NODES = 100_000

/** A value's items, when it's an array in place or in an object of its own: each one's text and mask. */
function items(p: Parsed, v: Text | undefined): Text[] {
  const num = refOf(v)
  let t = v
  if (num) {
    const o = p.byNum.get(num)
    if (!o) return []
    let s = ''
    for (let i = o.start; i < o.end; i++) s += String.fromCharCode(p.bytes[i])
    s = s.replace(/^\s*\d+\s+\d+\s+obj\s*/, '').replace(/\s*endobj[\s\S]*$/, '')
    // An array of its own holds only numbers, names and references here (/Kids, /Fields, /Nums of
    // labels that are references); one with strings is left as it is.
    if (/[(<]/.test(s.replace(/<</g, '').replace(/>>/g, ''))) return []
    t = text(s)
  }
  if (!t?.mask.trimStart().startsWith('[')) return []
  const m = t.mask.trim()
  const body = t.text.trim()
  const out: Text[] = []
  // Split at the top level: a value ends where valueEnd in relink.ts would end it.
  let i = 1
  const end = m.length - 1
  while (i < end) {
    while (i < end && /\s/.test(m[i])) i++
    if (i >= end) break
    const start = i
    const r = /^\d+\s+\d+\s+R(?![^\s/<>[\](){}%])/.exec(m.slice(i, i + 32))
    if (r) i += r[0].length
    else if (m.startsWith('<<', i) || m[i] === '[') {
      let depth = 0
      do {
        if (m.startsWith('<<', i)) {
          depth++
          i += 2
        } else if (m.startsWith('>>', i)) {
          depth--
          i += 2
        } else {
          if (m[i] === '[') depth++
          else if (m[i] === ']') depth--
          i++
        }
      } while (depth > 0 && i < end)
    } else if (m[i] === '(') i = m.indexOf(')', i) + 1 || end
    else {
      i++
      while (i < end && !/[\s/<>[\](){}%]/.test(m[i])) i++
    }
    out.push({ text: body.slice(start, i), mask: m.slice(start, i) })
  }
  return out
}

/** The page object a destination leads to: an array, or a name or string looked up in the catalog. */
function destPage(p: Parsed, dest: Text | undefined, names: (name: string) => Text | undefined, depth = 0): number {
  if (!dest || depth > 4) return 0
  const list = items(p, dest)
  if (list.length) return refOf(list[0])
  const dict = p.resolve(dest)
  if (dict) return destPage(p, get(dict, 'D'), names, depth + 1)
  const mask = dest.mask.trim()
  if (mask.startsWith('/')) return destPage(p, names(mask), names, depth + 1)
  if (mask.startsWith('(') && !p.encrypted) {
    const name = decodeString(dest.text.trim())
    return name === null ? 0 : destPage(p, names(`(${name})`), names, depth + 1)
  }
  return 0
}

/** Named destinations: by /Name from the catalog's /Dests, by (string) from its /Names tree. */
function destinations(p: Parsed): (name: string) => Text | undefined {
  let table: Map<string, Text> | undefined
  return (name) => {
    if (!table) {
      table = new Map()
      const catalog = p.catalog ?? EMPTY
      const dests = p.resolve(get(catalog, 'Dests'))
      if (dests) for (const [key, [, at, end]] of entries(dests)) table.set(`/${key}`, { text: dests.text.slice(at, end), mask: dests.mask.slice(at, end) })
      const tree = p.resolve(get(p.resolve(get(catalog, 'Names')) ?? EMPTY, 'Dests'))
      const seen = new Set<number>()
      const walk = (node: Text | undefined, depth: number) => {
        if (!node || depth > MAX_DEPTH || table!.size > MAX_NODES) return
        const pairs = items(p, get(node, 'Names'))
        for (let i = 0; i + 1 < pairs.length; i += 2) {
          const key = decodeString(pairs[i].text.trim())
          if (key !== null && !table!.has(`(${key})`)) table!.set(`(${key})`, pairs[i + 1])
        }
        for (const kid of items(p, get(node, 'Kids'))) {
          const num = refOf(kid)
          if (!num || seen.has(num)) continue
          seen.add(num)
          walk(p.dictOf(num) ?? undefined, depth + 1)
        }
      }
      if (!p.encrypted) walk(tree, 0)
    }
    return table.get(name)
  }
}

interface Item {
  num: number
  children: Item[]
  open: boolean
}

/** A destination array that leads to `page` instead. */
function retarget(v: Text, page: string): Text | undefined {
  const m = /^(\s*\[\s*)\d+\s+\d+\s+R/.exec(v.mask)
  return m ? { text: m[1] + page + v.text.slice(m[0].length), mask: m[1] + page + v.mask.slice(m[0].length) } : undefined
}

/**
 * Take out the bookmarks that lead to a page in `dead`: a bookmark's own bookmarks take its place.
 * One that leads to a page in `moved` leads to the page that took its place, where it says so in
 * the bookmark itself. The changed dictionaries go in `updates`, by object number.
 */
function pruneOutline(p: Parsed, dead: Set<number>, moved: Map<number, number>, updates: Map<number, Text>) {
  const rootNum = refOf(get(p.catalog ?? EMPTY, 'Outlines'))
  const root = rootNum ? p.dictOf(rootNum) : null
  if (!root) return
  const names = destinations(p)
  const seen = new Set<number>([rootNum])
  /** Bookmarks with a new destination, before their links are written. */
  const retargeted = new Map<number, Text>()
  let removed = false
  let count = 0
  const read = (first: number, depth: number): Item[] | null => {
    const out: Item[] = []
    for (let num = first; num; ) {
      if (seen.has(num) || depth > MAX_DEPTH || ++count > MAX_NODES) return null
      seen.add(num)
      const d = p.dictOf(num)
      if (!d) return null
      const kids = refOf(get(d, 'First')) ? read(refOf(get(d, 'First')), depth + 1) : []
      if (!kids) return null
      const action = p.resolve(get(d, 'A'))
      const goTo = action && get(action, 'S')?.mask.trim() === '/GoTo'
      const target = get(d, 'Dest') ?? (goTo ? get(action, 'D') : undefined)
      const item = { num, children: kids, open: Number(get(d, 'Count')?.mask ?? 0) > 0 }
      const page = target ? destPage(p, target, names) : 0
      if (dead.has(page)) {
        removed = true
        out.push(...kids)
        num = refOf(get(d, 'Next'))
        continue
      }
      out.push(item)
      const to = moved.get(page)
      if (to) {
        // In the bookmark's own /Dest, or in its action when that's written in the bookmark too.
        const changed = copy(d)
        const dest = get(d, 'Dest')
        const own = dest && retarget(dest, ref(p, to))
        const inAction = !dest && goTo && !refOf(get(d, 'A')) ? retarget(get(action!, 'D') ?? EMPTY, ref(p, to)) : undefined
        if (own) put(changed, 'Dest', own)
        else if (inAction) {
          const a = copy(action!)
          put(a, 'D', inAction)
          put(changed, 'A', a)
        }
        if (own || inAction) retargeted.set(num, changed)
      }
      num = refOf(get(d, 'Next'))
    }
    return out
  }
  const top = read(refOf(get(root, 'First')), 0)
  if (!top) return
  if (!removed) {
    for (const [num, d] of retargeted) updates.set(num, d)
    return
  }

  /** How many items show under `kids` when their parent is open. */
  const shown = (kids: Item[]): number => kids.reduce((n, k) => n + 1 + (k.open ? shown(k.children) : 0), 0)
  const link = (parent: number, kids: Item[], parentDict: Text) => {
    for (const key of ['First', 'Last', 'Count']) drop(parentDict, key)
    if (kids.length) {
      put(parentDict, 'First', text(ref(p, kids[0].num)))
      put(parentDict, 'Last', text(ref(p, kids.at(-1)!.num)))
    }
    kids.forEach((k, i) => {
      const d = copy(retargeted.get(k.num) ?? p.dictOf(k.num)!)
      put(d, 'Parent', text(ref(p, parent)))
      for (const key of ['Prev', 'Next']) drop(d, key)
      if (i > 0) put(d, 'Prev', text(ref(p, kids[i - 1].num)))
      if (i < kids.length - 1) put(d, 'Next', text(ref(p, kids[i + 1].num)))
      link(k.num, k.children, d)
      if (k.children.length) put(d, 'Count', text(String(k.open ? shown(k.children) : -shown(k.children))))
      updates.set(k.num, d)
    })
  }
  const r = copy(root)
  link(rootNum, top, r)
  if (top.length) put(r, 'Count', text(String(shown(top))))
  updates.set(rootNum, r)
}

/**
 * Take the widgets of the pages in `dead` (`annots`, their annotations) out of the form, and the
 * fields left without any widgets with them. Only the fields above them are read.
 */
function pruneFields(p: Parsed, annots: Set<number>, updates: Map<number, Text>) {
  const catalog = p.catalog
  const formValue = catalog ? get(catalog, 'AcroForm') : undefined
  const formNum = refOf(formValue)
  const form = (formNum ? p.dictOf(formNum) : formValue?.mask.startsWith('<<') ? formValue : undefined) ?? undefined
  if (!catalog || !form) return

  const dropped = new Set<number>()
  /** The kids each field loses, by its number; 0 for the form's own /Fields. */
  const losing = new Map<number, Set<number>>()
  /** Each parent's kids, read once: a form's page can have a hundred fields under one parent. */
  const kidsOf = new Map<number, Text[]>()
  const kids = (num: number) => {
    let list = kidsOf.get(num)
    if (!list) kidsOf.set(num, (list = items(p, get(p.dictOf(num) ?? EMPTY, 'Kids'))))
    return list
  }
  const lose = (num: number, depth: number) => {
    if (dropped.has(num) || depth > MAX_DEPTH) return
    dropped.add(num)
    const parent = refOf(get(p.dictOf(num) ?? EMPTY, 'Parent'))
    const lost = losing.get(parent) ?? new Set<number>()
    losing.set(parent, lost.add(num))
    // A field whose widgets all go goes too.
    const left = parent ? kids(parent) : []
    if (left.length && left.every((k) => lost.has(refOf(k)))) lose(parent, depth + 1)
  }
  for (const num of annots) if (WIDGET.test(p.dictOf(num)?.mask ?? '')) lose(num, 0)
  if (!dropped.size) return
  const without = (list: Text[], lost: Set<number>) => text(`[${list.filter((k) => !lost.has(refOf(k))).map((k) => k.text.trim()).join(' ')}]`)
  for (const [num, lost] of losing) {
    const d = num ? p.dictOf(num) : null
    if (!d || dropped.has(num)) continue
    const changed = copy(updates.get(num) ?? d)
    put(changed, 'Kids', without(kids(num), lost))
    updates.set(num, changed)
  }
  // Something else, like the tags of a tagged PDF, can still refer to them, so their answers and
  // the drawings of them go too.
  for (const n of dropped) {
    const d = updates.get(n) ?? p.dictOf(n)
    if (!d || !['V', 'RV', 'AP'].some((key) => get(d, key))) continue
    const changed = copy(d)
    for (const key of ['V', 'RV', 'AP']) drop(changed, key)
    updates.set(n, changed)
  }
  const newForm = copy(form)
  const fields = items(p, get(form, 'Fields'))
  const top = losing.get(0)
  if (top && fields.some((f) => top.has(refOf(f)))) put(newForm, 'Fields', without(fields, top))
  // The calculation order lists fields too.
  const order = items(p, get(form, 'CO'))
  if (order.some((f) => dropped.has(refOf(f)))) put(newForm, 'CO', without(order, dropped))
  if (newForm.text === form.text) return
  if (formNum) updates.set(formNum, newForm)
  else {
    const root = refOf(get(p.trailer, 'Root'))
    const c = copy(updates.get(root) ?? catalog)
    put(c, 'AcroForm', newForm)
    updates.set(root, c)
  }
}

interface Label {
  /** The label dictionary as written: inline or a reference. */
  value: Text
  /** Its numbering style (/S), prefix (/P, as written) and first number (/St). */
  style: string
  prefix: string
  first: number
  /** The object it's written in, when inline. */
  home: number
}

/**
 * Give each page that was in the file when it opened (`opened`, its pages' object numbers in
 * order) the label it had then. Pages added since continue the numbering of the page before them.
 */
function relabel(p: Parsed, opened: readonly number[], restored: ReadonlyMap<number, number>, live: number[], updates: Map<number, Text>) {
  const root = refOf(get(p.trailer, 'Root'))
  const catalog = p.catalog
  const value = catalog && get(catalog, 'PageLabels')
  if (!catalog || !value) return
  const treeNum = refOf(value)
  const tree = p.resolve(value)
  if (!tree) return
  // The number tree's ranges, by the page index each starts at.
  const ranges: [number, Label][] = []
  const seen = new Set<number>()
  const walk = (node: Text, home: number, depth: number): boolean => {
    if (depth > MAX_DEPTH) return false
    const nums = items(p, get(node, 'Nums'))
    const inline = !refOf(get(node, 'Nums'))
    for (let i = 0; i + 1 < nums.length; i += 2) {
      const start = Number(nums[i].mask)
      const label = p.resolve(nums[i + 1])
      if (!Number.isInteger(start) || !label) return false
      const st = get(label, 'St')
      ranges.push([start, {
        value: nums[i + 1],
        style: get(label, 'S')?.text.trim() ?? '',
        prefix: get(label, 'P')?.text.trim() ?? '',
        first: st ? Number(st.mask) : 1,
        home: refOf(nums[i + 1]) || !inline ? 0 : home,
      }])
    }
    for (const kid of items(p, get(node, 'Kids'))) {
      const num = refOf(kid)
      const d = num && !seen.has(num) ? p.dictOf(num) : null
      if (!d) return false
      seen.add(num)
      if (!walk(d, num, depth + 1)) return false
    }
    return ranges.length < MAX_NODES
  }
  if (!walk(tree, treeNum || root, 0) || !ranges.length) return
  ranges.sort((a, b) => a[0] - b[0])
  const home = treeNum || root
  // A string can't move into another object of an encrypted file: it's encrypted for its own.
  if (p.encrypted && ranges.some(([, l]) => l.home && l.home !== home && l.value.mask.includes('('))) return

  const was = new Map(opened.map((num, i) => [num, i]))
  // A page undo brought back has the place it had.
  for (const [from, to] of restored) if (was.has(from)) was.set(to, was.get(from)!)
  const labelAt = (index: number) => {
    let r = ranges[0]
    for (const range of ranges) if (range[0] <= index) r = range
    return { label: r[1], number: r[1].first + index - r[0] }
  }
  const out: { start: number; label: Label; number: number }[] = []
  live.forEach((page, index) => {
    const before = was.get(page)
    const last = out.at(-1)
    if (before === undefined) {
      if (!last) out.push({ start: 0, ...labelAt(0) })
      return
    }
    const want = labelAt(before)
    const fits = last && last.label.style === want.label.style && last.label.prefix === want.label.prefix && last.number + index - last.start === want.number
    if (!fits) out.push({ start: index, ...want })
  })
  const same = out.length === ranges.length && out.every((r, i) => r.start === ranges[i][0] && r.label === ranges[i][1] && r.number === r.label.first)
  if (same) return

  const nums = out.map(({ start, label, number }) => {
    if (number === label.first) return `${start} ${label.value.text.trim()}`
    const d = copy(p.resolve(label.value)!)
    put(d, 'St', text(String(number)))
    return `${start} ${d.text}`
  })
  // A label that's a reference keeps its strings in its own object; an inline one with a new /St
  // comes from a dictionary of its own that may be in another object.
  if (p.encrypted && out.some(({ label, number }) => number !== label.first && refOf(label.value) && label.value.mask.includes('('))) return
  const newTree = copy(tree)
  for (const key of ['Kids', 'Limits', 'Nums']) drop(newTree, key)
  put(newTree, 'Nums', text(`[${nums.join(' ')}]`))
  if (treeNum) updates.set(treeNum, newTree)
  else {
    const c = copy(updates.get(root) ?? catalog)
    put(c, 'PageLabels', newTree)
    updates.set(root, c)
  }
}

/** What a save needs to know about the pages since the document opened (see the worker's save). */
export interface PageChanges {
  /** The deleted pages' object numbers, each with its annotations', also when undo brought them back. */
  removed: ReadonlyMap<number, readonly number[]>
  /** Deleted pages that undo brought back, each with the copy it put in their place. */
  restored: ReadonlyMap<number, number>
  /** The pages' object numbers in order when the document opened, and now. */
  opened: readonly number[]
  current: readonly number[]
}

/**
 * In a file PDFium saved, take out what still refers to deleted pages: their bookmarks, their form
 * fields, and the page labels' places. Returns the file itself when there's nothing to change or
 * it can't be read.
 */
export function pagesRemoved(bytes: Uint8Array, { removed, restored, opened, current }: PageChanges): Uint8Array {
  try {
    const p = parse(bytes)
    const live = [...current]
    const liveSet = new Set(live)
    // Undo brings a page back as a new copy, which can be deleted again, and so on: a deleted
    // page is in the file as the last copy, if that's still there.
    const last = (num: number) => {
      for (let i = 0; restored.has(num) && i < MAX_DEPTH; i++) num = restored.get(num)!
      return num
    }
    const dead = new Set<number>()
    const moved = new Map<number, number>()
    for (const num of removed.keys()) {
      const now = last(num)
      if (liveSet.has(now)) {
        if (now !== num) moved.set(num, now)
      } else if (!liveSet.has(num)) dead.add(num)
    }
    const updates = new Map<number, Text>()
    if (dead.size || moved.size) pruneOutline(p, dead, moved, updates)
    if (dead.size) pruneFields(p, new Set([...dead].flatMap((n) => removed.get(n) ?? [])), updates)
    relabel(p, opened, restored, live, updates)
    if (!updates.size) return bytes
    for (const num of updates.keys()) p.dictOf(num)
    return rewrite(bytes, p, (o) => updates.get(o.num)?.text)
  } catch {
    return bytes
  }
}
