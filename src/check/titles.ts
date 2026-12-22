// Slides whose layout has no title placeholder, such as Blank, keep their title in a plain text
// box, so nothing but its look says it's the title. The layout check compares those titles, and a
// slide an agent adds copies the look of the deck's own (collab/agents/slides.ts).

import { grouped } from '../collab/agents/common'
import type { Element, SlidesEngine } from '../engine/slides/engine'
import type { Problem } from './types'

const elementsOf = (e: SlidesEngine, i: number) => JSON.parse(e.doc.elements(i)) as Element[]

const isText = (el: Element) => (el.type === 'text' || el.type === 'shape') && !el.placeholder && !!el.text.trim() && !!el.textStyle?.fontSize

/**
 * The plain text box that is slide `i`'s title: one line of the slide's largest text, near its
 * top. Null when the slide has a title placeholder, or nothing that's clearly one.
 */
export function plainTitle(e: SlidesEngine, i: number, els = elementsOf(e, i)): Element | null {
  if (els.some((el) => el.placeholder === 'title' || el.placeholder === 'ctrTitle')) return null
  const texts = els.filter(isText).sort((a, b) => a.y - b.y)
  const named = texts.find((el) => /^title\b/i.test(el.name))
  const title = named ?? texts[0]
  if (!title || title.y > e.height * 0.3 || title.rotation || title.text.includes('\n')) return null
  // One that says it's the title is, even when its text has been made smaller than the rest.
  return named || texts.every((el) => el.textStyle!.fontSize! <= title.textStyle!.fontSize!) ? title : null
}

/** The plain text box that holds what slide `i` says under its plain title, if one clearly does. */
function plainBody(e: SlidesEngine, i: number, title: Element, els = elementsOf(e, i)): Element | null {
  const under = els.filter((el) => isText(el) && el.id !== title.id && el.y >= title.y && !el.rotation)
  return under.find((el) => /^(content|body)\b/i.test(el.name)) ?? under.find((el) => el.width >= e.width * 0.6 && el.height >= e.height * 0.3) ?? null
}

/** The title most of `titles` look like, when most agree. */
function common(titles: Element[]): Element | null {
  const counts = titles.map((t) => titles.filter((o) => alike(o, t)).length)
  const most = Math.max(0, ...counts)
  return most >= 2 && most * 2 > titles.length ? titles[counts.indexOf(most)] : null
}

/** The title and body boxes a new slide `i` should look like: those of the nearest slide before
 * it, or else after, on the same layout, whose title isn't the odd one out. */
export function boxesLike(e: SlidesEngine, i: number): { slide: number; title: Element; body: Element | null } | null {
  const others = [...e.slides.keys()].filter((k) => k !== i && e.slides[k].layout === e.slides[i].layout)
  const near = [...others.filter((k) => k < i).reverse(), ...others.filter((k) => k > i)]
  const usual = common(near.flatMap((slide) => plainTitle(e, slide) ?? []))
  let found: { slide: number; title: Element; body: Element | null } | null = null
  for (const slide of near) {
    const els = elementsOf(e, slide)
    const title = plainTitle(e, slide, els)
    if (!title || (usual && !alike(title, usual))) continue
    const body = plainBody(e, slide, title, els)
    if (body) return { slide, title, body }
    found ??= { slide, title, body }
  }
  return found
}

const look = (el: Element) => ({ font: el.textStyle?.fontFamily ?? '', size: el.textStyle?.fontSize ?? 0, bold: !!el.textStyle?.bold })
const close = (a: number, b: number) => Math.abs(a - b) < 1.5
const alike = (a: Element, b: Element) => {
  const [x, y] = [look(a), look(b)]
  return close(a.x, b.x) && close(a.y, b.y) && x.font === y.font && x.size === y.size && x.bold === y.bold
}
const say = (el: Element) => `${look(el).font} ${look(el).size} pt${look(el).bold ? ' bold' : ''}`.trim()

/** Plain titles that look or sit differently than most on the same layout. */
export function plainTitles(e: SlidesEngine): Problem[] {
  const layouts = new Map<string | null, { slide: number; el: Element }[]>()
  e.slides.forEach((s, slide) => {
    const el = plainTitle(e, slide)
    if (el) layouts.set(s.layout ?? null, [...(layouts.get(s.layout ?? null) ?? []), { slide, el }])
  })
  const problems: Problem[] = []
  for (const titles of layouts.values()) {
    const model = common(titles.map((t) => t.el))
    if (!model) continue
    for (const { slide, el } of titles) {
      if (alike(el, model)) continue
      const [dx, dy] = [el.x - model.x, el.y - model.y]
      const differs = [
        say(el) !== say(model) && `is ${say(el)}, and the other slides’ titles are ${say(model)}`,
        (!close(dx, 0) || !close(dy, 0)) &&
          `sits ${[!close(dy, 0) && `${Math.round(Math.abs(dy))} px ${dy > 0 ? 'lower' : 'higher'}`, !close(dx, 0) && `${Math.round(Math.abs(dx))} px further ${dx > 0 ? 'right' : 'left'}`].filter(Boolean).join(' and ')} than ${say(el) !== say(model) ? 'them' : 'on the other slides'}`,
      ].filter(Boolean)
      problems.push({
        id: `title-style:${slide + 1}:${el.id}`,
        kind: 'title-style',
        where: `Slide ${slide + 1}`,
        text: `The title ${differs.join('. It ')}.`,
        fix: 'Match the others',
        place: { slide, shape: el.id },
        apply: () =>
          grouped(e, () => {
            e.run({ cmd: 'setActive', index: slide })
            if (e.state.editing) e.run({ cmd: 'endEdit' })
            e.run({ cmd: 'selectFrames', ids: [Number(el.id)] })
            e.run({ cmd: 'setBox', id: Number(el.id), x: model.x, y: model.y, w: model.width, h: model.height, rot: 0 })
            const s = model.textStyle!
            e.run({ cmd: 'textStyle', patch: { ...(s.fontFamily ? { fontFamily: s.fontFamily } : {}), fontSize: s.fontSize, bold: !!s.bold, ...(s.color ? { color: s.color } : {}) } })
          }),
      })
    }
  }
  return problems
}
