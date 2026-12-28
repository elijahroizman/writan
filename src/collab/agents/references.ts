// An agent's captions, cross-references, bookmarks, tables of contents and indexes in a Word document.

import type { CaptionNumbers, IndexEntry, RefItem, RefPart, References, RefShow, RefTarget, WordEngine } from '../../engine/word/engine'
import { type Answer, type Args, bool, clip, doc, int, need, paraRef, plural, str, type Tool, ToolError, wordsIn } from './common'

/** Kinds of caption numbers, by an agent's names for them. */
const FORMATS: Record<string, string> = { '1': 'decimal', a: 'lowerLetter', A: 'upperLetter', i: 'lowerRoman', I: 'upperRoman' }
const SHOWS: Record<string, { show: RefShow; part?: RefPart }> = {
  text: { show: 'text' },
  label_and_number: { show: 'text', part: 'label' },
  caption_text: { show: 'text', part: 'text' },
  number: { show: 'relativeNumber' },
  full_number: { show: 'fullNumber' },
  page: { show: 'page' },
  above_or_below: { show: 'place' },
}

export const REFERENCE_TOOLS: Tool[] = [
  {
    name: 'edit_caption',
    description:
      'Word: adds a caption like “Figure 1: The harbor” to the picture, table or equation in paragraph `paragraph`, or to that paragraph, and numbers the others again. On a caption’s own paragraph it changes that one: give only what changes. Never type the number yourself.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        paragraph: paraRef('The one with the picture or equation, one in the table, or the caption'),
        label: { type: 'string', description: 'Figure, Table, Equation or your own. Default: what fits.' },
        text: { type: 'string', description: 'What comes after the number, like ": The harbor".' },
        above: { type: 'boolean', description: 'Default: above a table, below the rest.' },
        label_shown: { type: 'boolean', description: 'false leaves only the number.' },
        numbers: { type: 'string', enum: Object.keys(FORMATS), description: 'For every caption with this label.' },
        chapter: { type: 'integer', description: 'The heading level whose number goes in front, like 1 for “Figure 2-1”, or 0 for none. For every caption with this label.' },
        remove: { type: 'boolean', description: 'Takes the caption out.' },
      },
      required: ['document', 'paragraph'],
    },
  },
  {
    name: 'edit_cross_reference',
    description:
      'Word: puts a cross-reference in paragraph `paragraph`, which update_fields keeps right as numbers and pages change. With only `document`, lists the captions, headings, numbered items, notes and bookmarks to refer to.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        paragraph: paraRef('Where it goes'),
        after_text: { type: 'string', description: 'The words it goes right after, like "as shown in ". Default: the end of the paragraph.' },
        to: paraRef('The heading, numbered item or caption it’s to'),
        to_bookmark: { type: 'string', description: 'Instead of `to`.' },
        to_footnote: { type: 'string', description: 'Instead of `to`: a footnote’s number.' },
        to_endnote: { type: 'string', description: 'Instead of `to`: an endnote’s number.' },
        show: { type: 'string', enum: Object.keys(SHOWS), description: 'Default: a caption’s label and number, a note’s or numbered item’s number, or the text.' },
        say_above_or_below: { type: 'boolean', description: 'After a numbered item’s number, or instead of a page number on the same page.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'edit_bookmark',
    description: 'Word: puts a bookmark on a paragraph, or on `text` in it, moves the one with that name there, or deletes it.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        name: { type: 'string', description: 'A letter first, then letters, digits and underscores.' },
        paragraph: paraRef('The paragraph it’s on'),
        text: { type: 'string', description: 'Only these words of it.' },
        delete: { type: 'boolean' },
      },
      required: ['document', 'name'],
    },
  },
  {
    name: 'insert_contents',
    description: 'Word: puts a table of contents of the headings after paragraph `after`, or with `captions`, a table of figures.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        after: paraRef('0 for the start'),
        captions: { type: 'string', description: 'The label of the captions to list, like "Figure".' },
      },
      required: ['document', 'after'],
    },
  },
  {
    name: 'edit_index_entry',
    description:
      'Word: marks something in paragraph `paragraph` for the index, which lists the page it’s on after update_fields. With only `document`, lists the entries there are. With `number`, changes that one: give only what changes.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        paragraph: paraRef('The one it’s in'),
        text: { type: 'string', description: 'The words the mark goes after. Default: the end of the paragraph.' },
        everywhere: { type: 'boolean', description: 'Marks the first `text` in every paragraph that has it.' },
        entry: { type: 'string', description: 'What the index says. Default: `text`.' },
        subentry: { type: 'string', description: 'What it says below that, with a colon before a deeper level.' },
        see: { type: 'string', description: 'Instead of a page, like "See Harbor".' },
        bookmark: { type: 'string', description: 'The bookmark with the pages it’s about, instead of the page it’s on.' },
        bold: { type: 'boolean', description: 'The page number’s.' },
        italic: { type: 'boolean', description: 'The page number’s.' },
        number: { type: 'integer', description: 'An entry that’s there, by its number in the list.' },
        remove: { type: 'boolean', description: 'Takes entry `number` out.' },
      },
      required: ['document'],
    },
  },
  {
    name: 'edit_index',
    description: 'Word: puts an index of the marked entries after paragraph `paragraph`, or on a paragraph in an index, changes that one.',
    inputSchema: {
      type: 'object',
      properties: {
        document: doc,
        paragraph: paraRef('The one it goes after, or one in it'),
        columns: { type: 'integer', description: '1 to 4. Default: 2.' },
        letters: { type: 'boolean', description: 'Puts each letter above its entries.' },
        subentries_in_line: { type: 'boolean', description: 'On the line of their entry.' },
        page_numbers_right: { type: 'boolean', description: 'After a line of dots.' },
        remove: { type: 'boolean', description: 'Takes the index out.' },
      },
      required: ['document', 'paragraph'],
    },
  },
  {
    name: 'update_fields',
    description: 'Word: brings caption numbers, cross-references, tables of contents and indexes up to date. Do it after changing headings, captions, numbered items or index entries.',
    inputSchema: { type: 'object', properties: { document: doc }, required: ['document'] },
  },
]

interface Para {
  path: number[]
  text: string
}

/** What the tools need of a Word document's paragraphs, as word.ts has them. */
export interface Paragraphs {
  now: () => Para[]
  /** Paragraph `args[k]`, by number or id. */
  at: (k: string) => number | undefined
  /** Selects the first picture or equation in a paragraph. */
  pick: (n: number) => void
  after: (from: number, to: number) => () => string
}

export function referenceTool(e: WordEngine, name: string, args: Args, paras: Paragraphs): Answer {
  const all = paras.now()
  const para = (n: number) => {
    if (n < 1 || n > all.length) throw new ToolError(`There’s no paragraph ${n}; the document has ${all.length}.`)
    return all[n - 1]
  }
  const select = (p: Para, from = 0, to = from) => e.run({ cmd: 'select', anchor: [p.path, from], focus: [p.path, to] })
  const change = (draft: { do: string; [key: string]: unknown }, failed: string) => {
    if (!e.run({ cmd: 'references', draft })) throw new ToolError(failed)
  }
  const there = () => e.references()!
  const numberOf = (path: number[] | undefined) => (path ? paras.now().findIndex((p) => p.path.join() === path.join()) + 1 : 0)

  switch (name) {
    case 'edit_caption': {
      const n = need(paras.at('paragraph'), 'paragraph')
      const p = para(n)
      select(p)
      let found = there()
      const now = found.caption
      if (bool(args, 'remove')) {
        if (!now) throw new ToolError(`Paragraph ${n} isn’t a caption.`)
        change({ do: 'removeCaption' }, 'That caption can’t be taken out.')
        return { text: 'Took the caption out, and numbered the rest again.' }
      }
      if (!now && p.text.includes('￼')) {
        paras.pick(n)
        found = there()
      }
      const label = str(args, 'label')?.trim() || now?.label || { table: 'Table', equation: 'Equation', picture: 'Figure', none: 'Figure' }[found.item ?? 'none']
      const known = found.labels.find((l) => l.label.toLowerCase() === label.toLowerCase())
      const format = str(args, 'numbers')
      if (format !== undefined && !FORMATS[format]) throw new ToolError(`numbers is one of ${Object.keys(FORMATS).join(', ')}.`)
      const chapter = int(args, 'chapter')
      if (chapter !== undefined && (chapter < 0 || chapter > 9)) throw new ToolError('chapter is a heading level, 1 to 9, or 0.')
      const was: CaptionNumbers = known?.numbers ?? { format: 'decimal', chapter: null, between: '-' }
      const numbers = { ...was, ...(format ? { format: FORMATS[format] } : {}), ...(chapter === undefined ? {} : { chapter: chapter || null }) }
      const shown = bool(args, 'label_shown')
      change(
        {
          do: 'caption',
          label: known?.label ?? label,
          text: str(args, 'text') ?? now?.text ?? '',
          above: bool(args, 'above') ?? found.item === 'table',
          bare: shown === undefined ? (now?.bare ?? false) : !shown,
          numbers,
          change: !!now,
        },
        `A caption can’t go there${/^\p{L}/u.test(label) ? '' : ': its label starts with a letter'}.`,
      )
      const at = numberOf((JSON.parse(e.doc.selection()) as { focus: [number[], number] }).focus[0])
      return { text: now ? 'Changed the caption.' : `The caption is paragraph ${at}.`, after: paras.after(at, at) }
    }
    case 'edit_cross_reference': {
      const found = there()
      if (args.paragraph === undefined) return { text: listed(found, numberOf) }
      const [to, kind] = target(args, found, paras.at('to'), para)
      const asked = str(args, 'show')
      if (asked !== undefined && !SHOWS[asked]) throw new ToolError(`show is one of ${Object.keys(SHOWS).join(', ')}.`)
      const own: Record<string, { show: RefShow; part?: RefPart }> = { caption: SHOWS.label_and_number, note: { show: 'note' }, numbered: SHOWS.number }
      // A note has no text to show but its number.
      const show = kind === 'note' && !['page', 'above_or_below'].includes(asked ?? '') ? own.note : asked ? SHOWS[asked] : (own[kind] ?? SHOWS.text)
      const n = need(paras.at('paragraph'), 'paragraph')
      const p = para(n)
      const words = str(args, 'after_text')
      const at = words === undefined ? undefined : wordsIn(p.text, words, true)[0]
      if (words !== undefined && !at) throw new ToolError(`“${words}” isn’t in paragraph ${n}.`)
      select(p, at ? at[1] : p.text.length)
      change({ do: 'reference', to, part: show.part ?? 'whole', show: show.show, place: bool(args, 'say_above_or_below') ?? false, link: true }, 'It has nothing like that to show. Give another `show`.')
      return { text: 'Put in the cross-reference.', after: paras.after(n, n) }
    }
    case 'edit_bookmark': {
      const mark = need(str(args, 'name')?.trim(), 'name')
      if (bool(args, 'delete')) {
        change({ do: 'removeBookmark', name: mark }, `There’s no bookmark “${mark}”.`)
        return { text: `Deleted the bookmark “${mark}”.` }
      }
      const n = need(paras.at('paragraph'), 'paragraph, the one it’s on')
      const p = para(n)
      const words = str(args, 'text')
      const at = words === undefined ? ([0, p.text.length] as const) : wordsIn(p.text, words, true)[0]
      if (!at) throw new ToolError(`“${words}” isn’t in paragraph ${n}.`)
      select(p, ...at)
      change({ do: 'bookmark', name: mark }, 'A bookmark’s name starts with a letter and has only letters, digits and underscores, 40 at most.')
      return { text: `The bookmark “${mark}” is on ${words === undefined ? `paragraph ${n}` : `“${clip(words)}”`}.` }
    }
    case 'insert_contents': {
      const n = need(paras.at('after'), 'after')
      if (n === 0) select(para(1))
      else select(para(n), para(n).text.length)
      const label = str(args, 'captions')?.trim()
      if (label) {
        const known = there().labels.find((l) => l.label.toLowerCase() === label.toLowerCase())
        change({ do: 'figures', label: known?.label ?? label }, 'A table of figures can’t go there.')
      } else if (!e.run({ cmd: 'insertContents' })) throw new ToolError('A table of contents can’t go there.')
      return { text: `Put in a table of ${label ? 'figures' : 'contents'}.`, after: () => `\n${plural(paras.now().length, 'paragraph')} now. Read the document again for their numbers.` }
    }
    case 'edit_index_entry': {
      const found = there()
      const nth = int(args, 'number')
      const said = (e: IndexEntry) => [e.levels.join(' > '), e.see, e.range && `(pages of ${e.range})`].filter(Boolean).join('. ')
      if (nth === undefined && args.paragraph === undefined && !bool(args, 'everywhere')) {
        return { text: found.entries.map((e, i) => `${i + 1}. ${clip(said(e))}`).join('\n') || 'Nothing is marked for an index yet.' }
      }
      const now = nth === undefined ? undefined : found.entries[nth - 1]
      if (nth !== undefined && !now) throw new ToolError(`There’s no entry ${nth}; the document has ${found.entries.length}.`)
      const spot = now && { nth: nth! - 1, levels: now.levels }
      if (bool(args, 'remove')) {
        if (!now) throw new ToolError('Give `number`, the entry to take out.')
        change({ do: 'removeIndexEntry', entry: spot }, 'That entry can’t be taken out.')
        return { text: `Took out the entry “${said(now)}”.` }
      }
      const words = str(args, 'text')
      const first = str(args, 'entry')?.trim() || now?.levels[0] || words
      const under = str(args, 'subentry')
      const levels = [need(first, 'entry, or text'), ...(under === undefined ? (now?.levels.slice(1) ?? []) : under.split(':').map((l) => l.trim()).filter(Boolean))]
      // It says one or the other: what's asked for takes the place of what it said.
      const see = str(args, 'see') ?? (str(args, 'bookmark') ? null : (now?.see ?? null))
      const range = str(args, 'bookmark') ?? (see ? null : (now?.range ?? null))
      if (range && !found.bookmarks.some((b) => 'mark' in b.to && b.to.mark.toLowerCase() === range.toLowerCase())) throw new ToolError(`There’s no bookmark “${range}”. edit_bookmark makes one.`)
      const draft = { do: 'indexEntry', levels, see, range, bold: bool(args, 'bold') ?? now?.bold ?? false, italic: bool(args, 'italic') ?? now?.italic ?? false }
      if (now) {
        change({ ...draft, change: spot }, 'That entry can’t be changed.')
        return { text: 'Changed the entry.' }
      }
      if (bool(args, 'everywhere')) {
        const everywhere = need(words, 'text')
        const where = paras.now().find((p) => wordsIn(p.text, everywhere, true)[0])
        if (!where) throw new ToolError(`“${everywhere}” isn’t in the document.`)
        select(where, ...wordsIn(where.text, everywhere, true)[0])
        change({ ...draft, all: true }, `“${everywhere}” isn’t in the text as whole words, or is marked already.`)
        return { text: `Marked “${everywhere}” ${plural(there().entries.length - found.entries.length, 'time')}.` }
      }
      const n = need(paras.at('paragraph'), 'paragraph')
      const p = para(n)
      const at = words === undefined ? undefined : wordsIn(p.text, words, true)[0]
      if (words !== undefined && !at) throw new ToolError(`“${words}” isn’t in paragraph ${n}.`)
      select(p, at ? at[1] : p.text.length)
      change(draft, 'An index entry can’t go there.')
      return { text: `Marked “${levels.join(' > ')}” in paragraph ${n}.` }
    }
    case 'edit_index': {
      const n = need(paras.at('paragraph'), 'paragraph')
      const p = para(n)
      select(p, p.text.length)
      const now = there().index
      if (bool(args, 'remove')) {
        if (!now) throw new ToolError(`Paragraph ${n} isn’t in an index.`)
        change({ do: 'removeIndex' }, 'That index can’t be taken out.')
        return { text: 'Took the index out. The entries are still marked.' }
      }
      const columns = int(args, 'columns') ?? now?.look.columns ?? 2
      if (columns < 1 || columns > 4) throw new ToolError('columns is 1 to 4.')
      const look = {
        columns,
        headings: bool(args, 'letters') ?? now?.look.headings ?? false,
        runIn: bool(args, 'subentries_in_line') ?? now?.look.runIn ?? false,
        right: bool(args, 'page_numbers_right') ?? now?.look.right ?? false,
        leader: now?.look.leader ?? 'dot',
      }
      change({ do: 'index', ...look, change: !!now }, 'An index can’t go there.')
      return { text: now ? 'Changed the index.' : 'Put in the index.', after: () => `\n${plural(paras.now().length, 'paragraph')} now. Read the document again for their numbers.` }
    }
    case 'update_fields': {
      const { found, updated, missing, skipped, captions, tables, indexes, tablesSkipped } = e.run<Record<'found' | 'updated' | 'missing' | 'skipped' | 'captions' | 'tables' | 'indexes' | 'tablesSkipped', number>>({ cmd: 'updateFields' })
      const left = [missing && `${plural(missing, 'cross-reference')} to something that’s gone`, skipped && `${plural(skipped, 'cross-reference')} Writan can’t work out`, tablesSkipped && `${plural(tablesSkipped, 'table or index', 'tables or indexes')} with options Writan doesn’t follow`].filter(Boolean)
      return { text: `Updated ${plural(updated, 'cross-reference')} of ${found}, ${plural(captions, 'caption number')}, ${plural(tables, 'table of contents or figures', 'tables of contents or figures')} and ${plural(indexes, 'index', 'indexes')}.${left.length ? ` Left as they were: ${left.join(', ')}.` : ''}` }
    }
  }
  throw new ToolError(`${name} isn’t for Word documents.`)
}

/** What a cross-reference is to, and what kind of thing that is. */
function target(args: Args, found: References, to: number | undefined, para: (n: number) => Para): [RefTarget, string] {
  const mark = str(args, 'to_bookmark')
  if (mark !== undefined) {
    const known = found.bookmarks.find((b) => 'mark' in b.to && b.to.mark.toLowerCase() === mark.toLowerCase())
    if (!known) throw new ToolError(`There’s no bookmark “${mark}”. edit_bookmark makes one.`)
    return [known.to, 'bookmark']
  }
  for (const [k, notes] of [['to_footnote', found.footnotes], ['to_endnote', found.endnotes]] as const) {
    if (args[k] === undefined) continue
    const note = notes.find((i) => i.number === String(args[k]).trim())
    if (!note) throw new ToolError(`There’s no ${k.slice(3)} ${String(args[k])}.`)
    return [note.to, 'note']
  }
  const n = need(to, 'to, the paragraph it’s to, or to_bookmark, to_footnote or to_endnote')
  const { path } = para(n)
  const is = (i: RefItem) => i.path?.join() === path.join()
  if (found.labels.some((l) => l.captions.some(is))) return [{ path }, 'caption']
  return [{ path }, found.headings.some(is) ? 'heading' : found.numbered.some(is) ? 'numbered' : 'text']
}

/** What there is to refer to, a line for each. */
function listed(found: References, numberOf: (path: number[] | undefined) => number): string {
  const lines = (title: string, items: RefItem[], how: (i: RefItem) => string) => (items.length ? [`${title}:`, ...items.slice(0, 200).map((i) => `- ${how(i)}${i.text ? ` ${clip(i.text)}` : ''}`)] : [])
  const paragraph = (i: RefItem) => `[${numberOf(i.path) || 'in a text box'}]${i.number ? ` ${i.number}` : ''}`
  const out = [
    ...found.labels.flatMap((l) => lines(`${l.label} captions`, l.captions, paragraph)),
    ...lines('Headings', found.headings, paragraph),
    ...lines('Numbered items', found.numbered, paragraph),
    ...lines('Footnotes', found.footnotes, (i) => i.number ?? ''),
    ...lines('Endnotes', found.endnotes, (i) => i.number ?? ''),
    ...lines('Bookmarks', found.bookmarks, (i) => ('mark' in i.to ? i.to.mark : '')),
  ]
  return out.length ? out.join('\n') : 'There’s nothing to refer to yet: no captions, headings, numbered items, notes or bookmarks.'
}
