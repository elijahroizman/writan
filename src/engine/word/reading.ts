// What a screen reader gets of a Word document: the text around the caret (`WordDoc.reading`), put in the field
// that takes the keyboard as real paragraphs, headings, lists, links and tables, with its selection where the
// engine's is. The pages themselves are hidden from it. See "For screen readers" in docs/internals/word-engine.md.

import { inPlace } from '../../lib/inPlace'
import { isLinux } from '../../lib/platform'
import { webKit } from '../host'

/**
 * WebKitGTK leaves a picture out of a field's text but counts it in where the caret is, so Orca is a letter off in all
 * that comes after one. And Orca says nothing for a caret in a table there. So pictures are words, and cells paragraphs.
 */
const plain = webKit && isLinux

/** Some of a line: from `at` to `to` in the paragraph's text, which can be more or less than `text` has. */
interface Piece {
  at: number
  to: number
  text: string
  link?: boolean
  /** A picture, with `text` its description. */
  picture?: boolean
}

interface ReadPara {
  path: number[]
  heading?: number
  list?: [label: string, level: number]
  /** As they're broken on the page. */
  lines: Piece[][]
}

/** The paragraphs around the caret, and where the selection's ends are in them: which one, and the offset in it. */
export interface Reading {
  paragraphs: ReadPara[]
  tables: { path: number[]; rows: number; columns: number }[]
  anchor: [number, number]
  focus: [number, number]
}

/** The ends of a selection, as the engine's `select` takes them. */
export interface Ends {
  anchor: [path: number[], offset: number]
  focus: [path: number[], offset: number]
}

/** What's in the field: an element, or some text. `key` is the same for two that look the same. */
interface Item {
  tag: string
  attrs: Record<string, string>
  kids: Item[]
  text: string
  key: string
  /** What it is of the document's text, for what the caret can be at. */
  of?: { para: number; at: number; to: number }
  node?: Node
}

const TEXT = '#text'

const element = (tag: string, kids: Item[] = [], attrs: Record<string, string> = {}, of?: Item['of']): Item => ({ tag, attrs, kids, text: '', key: '', of })
const words = (text: string, para: number, at: number, to: number): Item => ({ tag: TEXT, attrs: {}, kids: [], text, key: '', of: { para, at, to } })

function setKeys(items: Item[]): string {
  let all = ''
  for (const item of items) {
    item.key = item.tag === TEXT ? JSON.stringify(item.text) : `<${item.tag} ${JSON.stringify(item.attrs)}>${setKeys(item.kids)}</>`
    all += item.key
  }
  return all
}

/** A paragraph's lines. Each is kept whole, and the field is so narrow that it breaks wherever it can: between them. */
function linesOf(p: ReadPara, para: number): Item[] {
  const out: Item[] = []
  p.lines.forEach((line, i) => {
    const pieces = line.map((piece) => ({ ...piece }))
    const end = pieces.at(-1)
    const last = i === p.lines.length - 1
    // The line breaks at its own space, which has to be outside of what's kept whole. WebKit otherwise takes the
    // start of the next line for the end of this one.
    const space = !last && !!end && !end.link && !end.picture && end.text.endsWith(' ') && end.to - end.at === end.text.length
    if (space) {
      end.text = end.text.slice(0, -1)
      end.to--
    }
    const kids = pieces
      .filter((piece) => piece.text || piece.picture)
      .map(({ at, to, text, link, picture }) => {
        // (A picture without a description has no `alt`, so it's still said to be one.)
        if (picture && plain) return words(text ? `Picture: ${text}` : 'Picture', para, at, to)
        if (picture) return element('img', [], text ? { alt: text } : {}, { para, at, to })
        return link ? element('span', [words(text, para, at, to)], { role: 'link' }) : words(text, para, at, to)
      })
    if (kids.length) out.push(element('span', kids, { class: 'wp-line' }))
    if (space) out.push(words(' ', para, end.to, end.to + 1))
    else if (!last && !end?.text.endsWith('\n')) out.push(element('wbr'))
  })
  // The caret needs something to be on in an empty paragraph, and after a break at the end of one.
  const end = p.lines.flat().at(-1)
  if (!out.length) out.push(element('br', [], {}, { para, at: 0, to: 0 }))
  else if (end?.text.endsWith('\n')) out.push(element('br'))
  return out
}

/** The paragraphs as elements, in their lists and tables. */
function build({ paragraphs, tables }: Reading): Item[] {
  const root: Item[] = []
  const made = new Map<string, Item>()
  /** The element made for `path`, made and put in `into` the first time. */
  const part = (path: number[], into: Item[], make: () => Item) => {
    const key = path.join()
    let item = made.get(key)
    if (!item) {
      made.set(key, (item = make()))
      into.push(item)
    }
    return item.kids
  }
  paragraphs.forEach((p, i) => {
    let into = root
    // A paragraph in a table is at its table, row, cell and block, and so on for a table in a cell.
    for (let n = 1; n < p.path.length && !plain; n += 3) {
      const table = tables.find((t) => t.path.join() === p.path.slice(0, n).join())
      const counts: Record<string, string> = table ? { 'aria-rowcount': String(table.rows), 'aria-colcount': String(table.columns) } : {}
      into = part(p.path.slice(0, n), into, () => element('table', [], counts))
      into = part(p.path.slice(0, n + 1), into, () => element('tr', [], { 'aria-rowindex': String(p.path[n] + 1) }))
      into = part(p.path.slice(0, n + 2), into, () => element('td', [], { 'aria-colindex': String(p.path[n + 1] + 1) }))
    }
    const lines = linesOf(p, i)
    if (p.heading) {
      // A numbered heading is a heading, not a list.
      if (p.list?.[0]) lines.unshift(words(`${p.list[0]} `, i, 0, 0))
      into.push(element(`h${Math.min(p.heading, 6)}`, lines, p.heading > 6 ? { 'aria-level': String(p.heading) } : {}))
    } else if (p.list) {
      const [label, level] = p.list
      let list = into.at(-1)
      if (list?.tag !== 'ul') into.push((list = element('ul')))
      const marker = `${label} `.replace(/["\\]/g, '\\$&')
      list.kids.push(element('li', lines, { 'aria-level': String(level), style: `list-style-type: "${marker}"` }))
    } else into.push(element('p', lines))
  })
  setKeys(root)
  return root
}

/** What's different between two texts, in whole characters: an emoji is two units, and two emoji can share either. */
function change(was: string, now: string): { from: number; to: number; text: string } {
  let from = 0
  while (from < was.length && from < now.length && was[from] === now[from]) from++
  if (/[\uD800-\uDBFF]/.test(was[from - 1] ?? '')) from--
  let to = was.length
  let end = now.length
  while (to > from && end > from && was[to - 1] === now[end - 1]) {
    to--
    end--
  }
  if (/[\uDC00-\uDFFF]/.test(was[to] ?? '')) {
    to++
    end++
  }
  return { from, to, text: now.slice(from, end) }
}

/** What the caret can be at, in order. */
function placesIn(items: Item[]): Item[] {
  return items.flatMap((item) => [...(item.of ? [item] : []), ...placesIn(item.kids)])
}

const indexIn = (node: Node): number => Array.prototype.indexOf.call(node.parentNode!.childNodes, node)
const textOf = (places: Item[]) => places.map((p) => p.text).join('')

/** Takes over the nodes of an item that looks the same. */
function adopt(now: Item, was: Item) {
  now.node = was.node
  now.kids.forEach((kid, i) => adopt(kid, was.kids[i]))
}

function make(item: Item): Node {
  if (item.tag === TEXT) return (item.node = document.createTextNode(item.text))
  const el = document.createElement(item.tag)
  for (const [name, value] of Object.entries(item.attrs)) el.setAttribute(name, value)
  el.append(...item.kids.map(make))
  return (item.node = el)
}

/** Everything in the field, in order. */
function nodesIn(field: Node): Node[] {
  const out: Node[] = []
  const walk = document.createTreeWalker(field)
  while (walk.nextNode()) out.push(walk.currentNode)
  return out
}

/**
 * Takes text out as the browser does for a key. Only then does WebKit tell a screen reader what's gone, for it to
 * read out. False if that did something else to the field: it can take out what's beside the text, or put in a break.
 */
function takeOut(field: HTMLElement, node: Text, from: number, to: number): boolean {
  const left = node.data.slice(0, from) + node.data.slice(to)
  const before = nodesIn(field)
  inPlace(field, () => {
    window.getSelection()?.setBaseAndExtent(node, from, node, to)
    document.execCommand('delete')
  })
  const after = nodesIn(field)
  return node.data === left && after.length === before.length && after.every((n, i) => n === before[i])
}

/**
 * Turns what's in `parent` into `now`, leaving what stays alone: a screen reader follows the element the caret is
 * in, and says what's put in.
 */
function update(parent: Node, was: Item[], now: Item[]) {
  let at = 0
  now.forEach((item, i) => {
    const same = was.findIndex((w, k) => k >= at && w.key === item.key)
    if (same >= 0) {
      for (; at < same; at++) parent.removeChild(was[at].node!)
      adopt(item, was[at++])
      return
    }
    const old = was[at]
    if (old?.tag !== item.tag || now.some((n, k) => k > i && n.key === old.key)) {
      parent.insertBefore(make(item), old?.node ?? null)
      return
    }
    at++
    item.node = old.node
    if (item.tag === TEXT) {
      const { from, to, text } = change(old.text, item.text)
      ;(item.node as Text).replaceData(from, to - from, text)
      return
    }
    const el = item.node as Element
    for (const name of Object.keys(old.attrs)) if (!(name in item.attrs)) el.removeAttribute(name)
    for (const [name, value] of Object.entries(item.attrs)) if (old.attrs[name] !== value) el.setAttribute(name, value)
    update(el, old.kids, item.kids)
  })
  for (; at < was.length; at++) parent.removeChild(was[at].node!)
}

/** Keeps the field as a screen reader should find it, and says what was done in it without the engine. */
export class ReadingField {
  private items: Item[] = []
  private reading: Reading | null = null
  /** Everything the caret can be at, in order. */
  private places: Item[] = []
  /** Where the selection was put, as it's read back. */
  private put = ''
  /** It's being changed from here, which the page view has nothing to do with. */
  changing = false

  constructor(private readonly field: HTMLElement) {}

  show(reading: Reading) {
    const items = build(reading)
    const places = placesIn(items)
    this.changing = true
    try {
      if (webKit && !this.takeGone(reading, places)) this.reset()
      update(this.field, this.items, items)
    } finally {
      this.changing = false
    }
    this.items = items
    this.reading = reading
    this.places = places
    this.place()
  }

  /**
   * Takes out what went from the caret's paragraph, for WebKit to tell. The lines come after: a word that only moved
   * to another one isn't gone. False if the field has to be made again.
   */
  private takeGone({ paragraphs, focus: [para] }: Reading, places: Item[]): boolean {
    const old = this.reading
    if (old?.paragraphs[old.focus[0]].path.join() !== paragraphs[para].path.join()) return true
    const was = this.places.filter((p) => p.of!.para === old.focus[0])
    const gone = change(textOf(was), textOf(places.filter((p) => p.of!.para === para)))
    if (gone.text || gone.from === gone.to) return true
    let { from, to } = gone
    for (const place of was) {
      if (from >= place.text.length) {
        from -= place.text.length
        to -= place.text.length
        continue
      }
      // Not what goes on in the next piece, and not all of one, which takes its element along.
      if (place.tag !== TEXT || to > place.text.length || to - from === place.text.length) return true
      place.text = place.text.slice(0, from) + place.text.slice(to)
      setKeys(this.items)
      return takeOut(this.field, place.node as Text, from, to)
    }
    return true
  }

  /** Puts the selection where the engine's is. */
  place() {
    const selection = window.getSelection()
    if (!this.reading || !selection) return
    const [anchor, focus] = [this.point(...this.reading.anchor), this.point(...this.reading.focus)]
    if (selection.anchorNode !== anchor[0] || selection.anchorOffset !== anchor[1] || selection.focusNode !== focus[0] || selection.focusOffset !== focus[1])
      selection.setBaseAndExtent(...anchor, ...focus)
    this.put = JSON.stringify(this.ends())
  }

  /** Forgets what's in the field, for when the browser changed it. It's made again by the next `show`. */
  reset() {
    this.field.replaceChildren()
    this.items = []
    this.places = []
    this.reading = null
  }

  /**
   * The selection if something other than `place` moved it, such as a screen reader or a braille display. Or `target`,
   * what an edit by the system is to replace, if that isn't what's selected.
   */
  moved(target?: StaticRange): Ends | 'all' | null {
    if (target?.collapsed) return null
    const ends = this.ends(target)
    if (!ends || JSON.stringify(ends) === this.put) return null
    if (target && this.isBreak(ends.anchor)) ends.anchor[1]++
    if (target) return JSON.stringify({ anchor: ends.focus, focus: ends.anchor }) === this.put ? null : ends
    const [first, last] = [this.places[0], this.places.at(-1)!]
    const whole = (end: Ends['anchor'], { of }: Item, offset: number) => end[0] === this.reading!.paragraphs[of!.para].path && end[1] === offset
    // All of the field is all of the document: it comes from a menu.
    return first !== last && whole(ends.anchor, first, first.of!.at) && whole(ends.focus, last, last.of!.to) ? 'all' : ends
  }

  /**
   * What the browser put in the field by itself, as input methods do, and what it took the place of where that isn't
   * the selection. `data` is the text, if the event said so. `gone` if it only took the selection out.
   */
  typed(data: string | null): { text: string; over?: Ends; gone?: boolean } {
    const was = textOf(this.places)
    const now = this.field.textContent ?? ''
    if (!this.reading) return { text: data ?? now }
    if (data === null && now === was) return { text: '' }
    const [from, to] = [this.textOffset(this.reading.anchor), this.textOffset(this.reading.focus)].sort((a, b) => a - b)
    const text = data ?? now.slice(from, now.length - (was.length - to))
    // (An input method that says it wrote nothing was cancelled.)
    if (now === was.slice(0, from) + text + was.slice(to)) return { text, gone: data === null && !text }
    // Writing that goes on from a word, or corrects it.
    const done = change(was, now)
    // Or that's at the start of a line, which WebKit takes for the end of the one before.
    if (done.text === data && done.from === from - 1 && done.to === (from === to ? done.from : to)) {
      const start = this.atText(done.from, false)
      if (start && this.isBreak(start)) return { text: data }
    }
    const [anchor, focus] = [this.atText(done.from, true), this.atText(done.to, false)]
    return now === was || !anchor || !focus ? { text: data ?? '' } : { text: done.text, over: { anchor, focus } }
  }

  /** Where `length` characters from the start of the selection show on screen: what an input method is composing. */
  composed(length: number): DOMRect | null {
    if (!this.reading) return null
    let left = Math.min(this.textOffset(this.reading.anchor), this.textOffset(this.reading.focus))
    const range = document.createRange()
    const walk = document.createTreeWalker(this.field, NodeFilter.SHOW_TEXT)
    let started = false
    for (let node = walk.nextNode() as Text | null; node; node = walk.nextNode() as Text | null) {
      if (!started && left <= node.length) {
        range.setStart(node, left)
        started = true
        left += length
      }
      if (started && left <= node.length) {
        range.setEnd(node, left)
        return range.getBoundingClientRect()
      }
      left -= node.length
    }
    return null
  }

  /** What an offset in a paragraph is in, as an index in `places`, and where in its text. */
  private placeAt(para: number, offset: number): [index: number, inText: number] {
    let best = -1
    for (const [i, { of }] of this.places.entries()) {
      if (of!.para !== para) continue
      best = i
      if (offset < of!.to) break
    }
    if (best < 0) return [best, 0]
    const { of, text } = this.places[best]
    return [best, offset <= of!.at ? 0 : of!.to - of!.at === text.length ? Math.min(offset - of!.at, text.length) : text.length]
  }

  /** The caret's place in the field for an offset in a paragraph. */
  private point(para: number, offset: number): [Node, number] {
    const [index, inText] = this.placeAt(para, offset)
    if (index < 0) return [this.field, 0]
    const { tag, node, of } = this.places[index]
    return tag === TEXT ? [node!, inText] : [node!.parentNode!, indexIn(node!) + (offset > of!.at ? 1 : 0)]
  }

  private ends(target?: StaticRange): Ends | null {
    const selection = window.getSelection()
    const [anchor, from, focus, to] = target
      ? [target.startContainer, target.startOffset, target.endContainer, target.endOffset]
      : [selection?.anchorNode, selection?.anchorOffset ?? 0, selection?.focusNode, selection?.focusOffset ?? 0]
    if (!anchor || !focus || !this.places.length || !this.field.contains(anchor) || !this.field.contains(focus)) return null
    return { anchor: this.offset(anchor, from), focus: this.offset(focus, to) }
  }

  /** Whether a place is right before the space that a line breaks at. */
  private isBreak([path, offset]: Ends['anchor']): boolean {
    return this.places.some(({ of, text, node }) => text === ' ' && of!.at === offset && this.reading!.paragraphs[of!.para].path.join() === path.join() && !(node!.parentNode as Element).closest('.wp-line'))
  }

  /** The other way round from `point`. */
  private offset(node: Node, offset: number): Ends['anchor'] {
    const path = (place: Item) => this.reading!.paragraphs[place.of!.para].path
    const here = this.places.find((p) => p.node === node)
    if (here) {
      const { at, to } = here.of!
      return [path(here), to - at === here.text.length ? at + offset : offset ? to : at]
    }
    const point = document.createRange()
    point.setStart(node, offset)
    const after = this.places.findIndex((p) => point.comparePoint(p.node!.parentNode!, indexIn(p.node!)) >= 0)
    const next = this.places[after]
    const before = this.places.at(after < 0 ? -1 : after - 1)!
    // At the end of a paragraph, what's next is in another one.
    const block = (node instanceof Element ? node : node.parentElement)?.closest('p, li, h1, h2, h3, h4, h5, h6')
    const atEnd = !next || (after > 0 && next.of!.para !== before.of!.para && !!block?.contains(before.node!))
    return atEnd ? [path(before), before.of!.to] : [path(next), next.of!.at]
  }

  /** How much text there is in the field before an offset in a paragraph. */
  private textOffset([para, offset]: [number, number]): number {
    const [index, inText] = this.placeAt(para, offset)
    return textOf(this.places.slice(0, Math.max(index, 0))).length + inText
  }

  /** The place in the document that's after so much of the field's text, at the start of a piece or the end of one. */
  private atText(offset: number, start: boolean): Ends['anchor'] | null {
    for (const { of, text } of this.places) {
      if (start ? offset < text.length : offset <= text.length) {
        const plain = of!.to - of!.at === text.length
        return [this.reading!.paragraphs[of!.para].path, plain ? of!.at + offset : start ? of!.at : of!.to]
      }
      offset -= text.length
    }
    const last = this.places.at(-1)
    return last && offset === 0 ? [this.reading!.paragraphs[last.of!.para].path, last.of!.to] : null
  }
}
