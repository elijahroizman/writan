// PDFium takes a deleted page out of the page tree, and nothing else: its bookmarks still point at
// it, so they lead nowhere, its form fields stay in the form with their answers, and the page
// labels (numbers like "iv" or "A-3") stay where they were by position, so every page after it
// shows the next page's label. pagesRemoved fixes that in the file a save writes; the open
// document isn't changed, so undo still has everything to put back.

import { security, type Security } from './crypt.ts'
import { drop, entries, get, mapStrings, parse, put, refOf, rewrite, stringBytes, type Text } from './relink.ts'

type Parsed = ReturnType<typeof parse>

const EMPTY: Text = { text: '<<>>', mask: '<<>>' }
const WIDGET = /\/Subtype\s*\/Widget(?![^\s/<>[\](){}%])/
const text = (s: string): Text => ({ text: s, mask: s })
const copy = (t: Text): Text => ({ text: t.text, mask: t.mask })
const ref = (p: Parsed, num: number) => `${num} ${p.byNum.get(num)?.gen ?? 0} R`
const MAX_DEPTH = 64
/** Outlines and field trees longer than this are left alone rather than walked on every save. */
const MAX_NODES = 100_000

/** Text with each string's content blanked out and its brackets written ( ), and comments blanked, as relink.ts masks a dictionary. */
function maskOf(s: string): string {
  let m = ''
  for (let i = 0; i < s.length; ) {
    const c = s[i]
    if (c === '(') {
      const start = i
      for (let depth = 0; i < s.length; i++) {
        if (s[i] === '\\') i++
        else if (s[i] === '(') depth++
        else if (s[i] === ')' && --depth === 0) break
      }
      i = Math.min(i + 1, s.length)
      m += '(' + ' '.repeat(Math.max(0, i - start - 2)) + (i - start > 1 ? ')' : '')
    } else if (c === '<' && s[i + 1] !== '<') {
      const start = i
      while (i < s.length && s[i] !== '>') i++
      i = Math.min(i + 1, s.length)
      m += '(' + ' '.repeat(Math.max(0, i - start - 2)) + (i - start > 1 ? ')' : '')
    } else if (c === '<' || c === '>') {
      m += s.slice(i, i + 2)
      i += 2
    } else if (c === '%') {
      const start = i
      while (i < s.length && s[i] !== '\n' && s[i] !== '\r') i++
      m += ' '.repeat(i - start)
    } else {
      m += c
      i++
    }
  }
  return m
}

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
    t = { text: s, mask: maskOf(s) }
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

/** Decrypts a string written in object `num`, or keeps it when the file isn't encrypted. */
type Strings = (num: number, data: Uint8Array) => Uint8Array | null

/** A string's bytes as a key, after decrypting it as object `home` holds it. */
const keyOf = (text: string, home: number, plain: Strings) => {
  const data = stringBytes(text.trim())
  const bytes = data && plain(home, data)
  return bytes ? `(${Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')})` : null
}

/** A named destination: its value, and where it's written so it can change. */
interface Named {
  value: Text
  /** The object holding it, and the keys from its dictionary down to /Dests (where `key` is the
   *  name) or to a /Names array (where `index` is the value's place). */
  holder: number
  path: string[]
  key: string
  index: number
  /** For a /Names array that's an object of its own, its number: its strings move into the holder. */
  array: number
}

/** A copy of a dictionary with the value at `path` changed by `change`. */
function setIn(d: Text, path: string[], change: (v: Text | undefined) => Text | undefined): Text | undefined {
  const out = copy(d)
  const [key, ...rest] = path
  const v = get(out, key)
  const next = rest.length ? (v?.mask.trimStart().startsWith('<<') ? setIn(v, rest, change) : undefined) : change(v)
  if (!next) return undefined
  put(out, key, next)
  return out
}

/** The page object a destination leads to: an array, or a name or string looked up in the catalog. `home`: the object it's written in. */
function destPage(p: Parsed, dest: Text | undefined, names: Map<string, Named>, home: number, plain: Strings, depth = 0): number {
  if (!dest || depth > 4) return 0
  const list = items(p, dest)
  if (list.length) return refOf(list[0])
  const dict = p.resolve(dest)
  if (dict) return destPage(p, get(dict, 'D'), names, refOf(dest) || home, plain, depth + 1)
  const mask = dest.mask.trim()
  const named = mask.startsWith('/') ? names.get(mask) : mask.startsWith('(') ? names.get(keyOf(dest.text, home, plain) ?? '') : undefined
  return named ? destPage(p, named.value, new Map(), named.holder, plain, depth + 1) : 0
}

/** Named destinations: by /Name from the catalog's /Dests, by (string) from its /Names tree. */
function destinations(p: Parsed, plain: Strings): Map<string, Named> {
  const table = new Map<string, Named>()
  const catalog = p.catalog ?? EMPTY
  const root = refOf(get(p.trailer, 'Root'))
  const destsValue = get(catalog, 'Dests')
  const dests = p.resolve(destsValue)
  if (dests) {
    const [holder, path] = refOf(destsValue) ? [refOf(destsValue), []] : [root, ['Dests']]
    for (const [key, [, at, end]] of entries(dests)) table.set(`/${key}`, { value: { text: dests.text.slice(at, end), mask: dests.mask.slice(at, end) }, holder, path, key, index: -1, array: 0 })
  }
  const namesValue = get(catalog, 'Names')
  const treeValue = get(p.resolve(namesValue) ?? EMPTY, 'Dests')
  const seen = new Set<number>()
  const walk = (node: Text | undefined, holder: number, path: string[], depth: number) => {
    if (!node || depth > MAX_DEPTH || table.size > MAX_NODES) return
    const pairs = items(p, get(node, 'Names'))
    const array = refOf(get(node, 'Names'))
    for (let i = 0; i + 1 < pairs.length; i += 2) {
      const key = keyOf(pairs[i].text, array || holder, plain)
      if (key !== null && !table.has(key)) table.set(key, { value: pairs[i + 1], holder, path: [...path, 'Names'], key: 'Names', index: i + 1, array })
    }
    for (const kid of items(p, get(node, 'Kids'))) {
      const n = refOf(kid)
      if (!n || seen.has(n)) continue
      seen.add(n)
      walk(p.dictOf(n) ?? undefined, n, [], depth + 1)
    }
  }
  // The tree's root is an object of its own, or written in the /Names dictionary, which may be written in the catalog.
  if (refOf(treeValue)) walk(p.resolve(treeValue), refOf(treeValue), [], 0)
  else if (refOf(namesValue)) walk(p.resolve(treeValue), refOf(namesValue), ['Dests'], 0)
  else walk(p.resolve(treeValue), root, ['Names', 'Dests'], 0)
  return table
}

/**
 * Point each named destination that leads to a page in `moved` at the page that took its place,
 * where it's written: in /Dests or a /Names node, or in a dictionary of its own with /D. Links and
 * bookmarks by name then lead there again.
 */
function retargetNames(p: Parsed, names: Map<string, Named>, moved: Map<number, number>, crypt: Crypt, updates: Map<number, Text>) {
  const plain = crypt.plain
  const root = refOf(get(p.trailer, 'Root'))
  for (const named of names.values()) {
    const page = destPage(p, named.value, new Map(), named.holder, plain)
    const to = moved.get(page)
    if (!to) continue
    const v = named.value
    const own = refOf(v)
    const dict = own ? p.dictOf(own) : v.mask.trimStart().startsWith('<<') ? v : null
    if (own && dict) {
      // A dictionary of its own with /D: change it there.
      const d = get(dict, 'D')
      const next = d && retarget(refOf(d) ? (arrayText(p, refOf(d)) ?? EMPTY) : d, ref(p, to))
      if (next) updates.set(own, (() => { const c = copy(updates.get(own) ?? dict); put(c, 'D', next); return c })())
      continue
    }
    // In place, in the holder: an array, a reference to one, or a dictionary with /D.
    let next: Text | undefined
    if (dict) {
      const d = get(dict, 'D')
      const array = d && retarget(refOf(d) ? (arrayText(p, refOf(d)) ?? EMPTY) : d, ref(p, to))
      if (array) {
        next = copy(dict)
        put(next, 'D', array)
      }
    } else next = retarget(own ? (arrayText(p, own) ?? EMPTY) : v, ref(p, to))
    if (!next) continue
    const holderNum = named.holder
    const holder = updates.get(holderNum) ?? (holderNum === root ? p.catalog : p.dictOf(holderNum))
    if (!holder) continue
    const value = next
    const changed = setIn(holder, named.index < 0 ? [...named.path, named.key] : named.path, (old) => {
      if (named.index < 0) return value
      const pairs = items(p, old)
      if (!pairs[named.index]) return undefined
      pairs[named.index] = value
      // A /Names array of its own is written into its node now, its keys encrypted for it.
      const moved = pairs.map((x, i): Text | null => {
        if (i % 2 || !named.array) return { text: x.text.trim(), mask: x.mask.trim() }
        const t = crypt.move(named.array, holderNum, x.text.trim())
        return t === null ? null : { text: t, mask: '(' + ' '.repeat(t.length - 2) + ')' }
      })
      if (moved.some((x) => !x)) return undefined
      return { text: `[${moved.map((x) => x!.text).join(' ')}]`, mask: `[${moved.map((x) => x!.mask).join(' ')}]` }
    })
    if (changed) updates.set(holderNum, changed)
  }
}

/** An array that's an object of its own, as text, or undefined. */
function arrayText(p: Parsed, num: number): Text | undefined {
  const list = items(p, { text: `${num} 0 R`, mask: `${num} 0 R` })
  if (!list.length) return undefined
  const t = `[${list.map((x) => x.text.trim()).join(' ')}]`
  return { text: t, mask: `[${list.map((x) => x.mask.trim()).join(' ')}]` }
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
function pruneOutline(p: Parsed, dead: Set<number>, moved: Map<number, number>, names: Map<string, Named>, plain: Strings, updates: Map<number, Text>) {
  const rootNum = refOf(get(p.catalog ?? EMPTY, 'Outlines'))
  const root = rootNum ? p.dictOf(rootNum) : null
  if (!root) return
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
      const page = target ? destPage(p, target, names, get(d, 'Dest') || !refOf(get(d, 'A')) ? num : refOf(get(d, 'A')), plain) : 0
      if (dead.has(page)) {
        removed = true
        out.push(...kids)
        num = refOf(get(d, 'Next'))
        continue
      }
      out.push(item)
      const to = moved.get(page)
      if (to) {
        // In the bookmark's own /Dest, or in its action: written in the bookmark too, or as an
        // object of its own, as Acrobat writes it. A name was pointed at the copy where it's defined.
        const changed = copy(d)
        const dest = get(d, 'Dest')
        const actionNum = refOf(get(d, 'A'))
        const array = (v: Text | undefined) => (v && refOf(v) ? arrayText(p, refOf(v)) : v)
        const own = dest && retarget(array(dest) ?? EMPTY, ref(p, to))
        const inAction = !dest && goTo ? retarget(array(get(action!, 'D')) ?? EMPTY, ref(p, to)) : undefined
        if (own) {
          put(changed, 'Dest', own)
          retargeted.set(num, changed)
        } else if (inAction && actionNum) {
          const a = copy(updates.get(actionNum) ?? action!)
          put(a, 'D', inAction)
          updates.set(actionNum, a)
        } else if (inAction) {
          const a = copy(action!)
          put(a, 'D', inAction)
          put(changed, 'A', a)
          retargeted.set(num, changed)
        }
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
  /** Its numbering style (/S), prefix (/P, decrypted, as a key) and first number (/St). */
  style: string
  prefix: string
  first: number
  /** The object its dictionary is written in: the tree node it's inline in, or its own. */
  from: number
}

/**
 * Give each page that was in the file when it opened (`opened`, its pages' object numbers in
 * order) the label it had then. Pages added since continue the numbering of the page before them.
 * In an encrypted file, a prefix that moves into another object is encrypted again for it.
 */
function relabel(p: Parsed, opened: readonly number[], restored: ReadonlyMap<number, number>, live: number[], crypt: Crypt, updates: Map<number, Text>) {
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
  let readable = true
  const walk = (node: Text, home: number, depth: number): boolean => {
    if (depth > MAX_DEPTH) return false
    const nums = items(p, get(node, 'Nums'))
    // An array of its own that couldn't be read leaves its labels unknown: better to leave the tree as it is.
    if (get(node, 'Nums') && !nums.length) return false
    const at = refOf(get(node, 'Nums')) || home
    for (let i = 0; i + 1 < nums.length; i += 2) {
      const start = Number(nums[i].mask)
      const label = p.resolve(nums[i + 1])
      if (!Number.isInteger(start) || !label) return false
      const st = get(label, 'St')
      const from = refOf(nums[i + 1]) || at
      const prefix = get(label, 'P')
      const key = prefix ? keyOf(prefix.text, from, crypt.plain) : ''
      if (key === null) readable = false
      ranges.push([start, { value: nums[i + 1], style: get(label, 'S')?.text.trim() ?? '', prefix: key ?? '', first: st ? Number(st.mask) : 1, from }])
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
  if (!walk(tree, treeNum || root, 0) || !ranges.length || !readable) return
  ranges.sort((a, b) => a[0] - b[0])
  const home = treeNum || root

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

  const nums: string[] = []
  for (const { start, label, number } of out) {
    // A label of its own stays where it is; one written in the tree, or given a new /St, is
    // written in the tree's object, its strings moved there.
    if (number === label.first && refOf(label.value)) {
      nums.push(`${start} ${label.value.text.trim()}`)
      continue
    }
    const d = number === label.first ? copy(label.value) : copy(p.resolve(label.value)!)
    if (number !== label.first) put(d, 'St', text(String(number)))
    const moved = crypt.move(label.from, home, d.text)
    if (moved === null) return
    nums.push(`${start} ${moved}`)
  }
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

/** Strings in an encrypted file: decrypted as one object holds them, and moved into another. */
interface Crypt {
  plain: Strings
  /** A value's text with its strings encrypted for object `to` instead of `from`, or null when one can't be read. */
  move: (from: number, to: number, value: string) => string | null
}

function cryptOf(p: Parsed, sec: Security | null): Crypt {
  const gen = (num: number) => p.byNum.get(num)?.gen ?? 0
  if (!sec) return { plain: (_, data) => data, move: (_from, _to, value) => value }
  const plain: Strings = (num, data) => sec.decryptString(num, gen(num), data)
  return {
    plain,
    move: (from, to, value) => {
      if (from === to) return value
      let failed = false
      const out = mapStrings(Uint8Array.from(value, (c) => c.charCodeAt(0)), (data) => {
        const bytes = plain(from, data)
        if (!bytes) failed = true
        return bytes && sec.encryptString(to, gen(to), bytes)
      })
      if (failed || !out) return null
      let t = ''
      for (const c of out) t += String.fromCharCode(c)
      return t
    },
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
 * fields, and the page labels' places; and lead what pointed at a page undo brought back to it
 * again. `password` opened the file, for its strings when it's encrypted. Returns the file itself
 * when there's nothing to change or it can't be read.
 */
export async function pagesRemoved(bytes: Uint8Array, { removed, restored, opened, current }: PageChanges, password = '', parsed?: Parsed): Promise<Uint8Array> {
  try {
    // `parsed`: the same file, already read by the step before (dropXfa).
    const p = parsed ?? parse(bytes)
    let sec: Security | null = null
    if (p.encrypted) {
      const dict = p.resolve(get(p.trailer, 'Encrypt'))
      sec = dict ? await security(p.trailer, dict, password).catch(() => null) : null
      if (!sec) return bytes
    }
    const crypt = cryptOf(p, sec)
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
    // Named destinations are read only when there's a bookmark to follow or a name to point again.
    const outline = !!refOf(get(p.catalog ?? EMPTY, 'Outlines'))
    if (moved.size || (dead.size && outline)) {
      const names = destinations(p, crypt.plain)
      if (moved.size) retargetNames(p, names, moved, crypt, updates)
      if (outline) pruneOutline(p, dead, moved, names, crypt.plain, updates)
    }
    // Also of a page that came back, whose fields are new objects (adoptFields).
    if (dead.size || moved.size) pruneFields(p, new Set([...dead, ...moved.keys()].flatMap((n) => removed.get(n) ?? [])), updates)
    relabel(p, opened, restored, live, crypt, updates)
    if (!updates.size) return bytes
    const dicts = [...updates].map(([num, d]) => ({ at: p.dictOf(num), text: d.text }))
    if (dicts.some(({ at }) => !at)) return bytes
    // Taking kids and answers out only shortens dictionaries: each is written where it was and
    // padded with spaces, so nothing moves. Anything longer takes the file written again.
    if (dicts.some(({ at, text }) => text.length > at!.end - at!.start)) return rewrite(bytes, p, (o) => updates.get(o.num)?.text)
    for (const { at, text } of dicts) {
      bytes.fill(0x20, at!.start, at!.end)
      for (let i = 0; i < text.length; i++) bytes[at!.start + i] = text.charCodeAt(i)
    }
    return bytes
  } catch {
    return bytes
  }
}
