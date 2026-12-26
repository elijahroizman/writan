import { useEffect, useRef, useState } from 'react'
import type { WordEngine } from '../engine/word/engine'
import type { SlidesEngine } from '../engine/slides/engine'
import { getEditor, useWorkspace, wakeTab, type DocTab } from '../state/workspace'
import type { SheetsEngine } from '../engine/sheets/engine'
import { pathStat } from '../lib/platform'
import { useCollab } from '../collab/state'
import { isRemotePath } from '../lib/remote'
import { documentKey, leftOut, sameScope, useDocumentGroups } from '../state/documentGroups'
import { useSettings } from '../state/settings'
import { columnName } from '../lib/columnName'
import { askHaiku, type Answer, type Question } from './haiku'
import { cellPosition, phrase, validPhrasing, type Phrasing } from './phrasing'
import type { OpenWorkbook } from './excelLinks'

export type TextEditor = WordEngine | SlidesEngine
export interface TextLink {
  id: string
  workbookName: string
  workbookPath: string | null
  tab?: string
  sheet: string
  cell: string
  rule: Phrasing
  value: number
  key: string
  start: number
  /** The cell's headings, to tell when it moved or became something else. */
  label: string
  fingerprint: number
}

export function validLink(item: unknown): item is TextLink {
  if (!item || typeof item !== 'object') return false
  const l = item as TextLink
  return [l.id, l.workbookName, l.sheet, l.cell, l.key, l.label].every(s => typeof s === 'string' && s.length > 0 && s.length < 4096)
    && (typeof l.workbookPath === 'string' || l.workbookPath === null)
    && (l.tab === undefined || typeof l.tab === 'string') && !!cellPosition(l.cell)
    && Number.isSafeInteger(l.start) && l.start >= 0 && Number.isFinite(l.value) && Number.isInteger(l.fingerprint) && validPhrasing(l.rule)
}

// Never match a namesake or read a path supplied by a document from disk.
export function sourceOf(link: TextLink, books: OpenWorkbook[]) {
  return books.find(b => !b.engine.disposed && (link.workbookPath ? b.path === link.workbookPath : b.tabId === link.tab))
}

/** A number in an open workbook, with the headings beside and above it. */
interface CellNumber { book: OpenWorkbook; sheet: string; cell: string; row: string; column: string; label: string; value: number; shown: string }

function numbersIn(books: OpenWorkbook[]): CellNumber[] {
  return books.flatMap(book => {
    const cells: [string, number, number, string, string, number, string][] = JSON.parse(book.engine.doc.livingCells())
    return cells.map(([sheet, r, c, row, column, value, shown]) =>
      ({ book, sheet, cell: columnName(c) + (r + 1), row, column, label: row + '\n' + column, value, shown }))
  })
}
const paragraphId = (key: string, text: string) => key + '\n' + text
const cellId = (n: { sheet: string; cell: string }) => n.sheet + '!' + n.cell

/** A link's cell, also after rows or columns went in above it: the one place on its sheet with its headings. */
function locate(link: TextLink, numbers: CellNumber[]) {
  const own = numbers.filter(n => n.sheet === link.sheet && n.label === link.label && (link.workbookPath ? n.book.path === link.workbookPath : n.book.tabId === link.tab))
  return own.find(n => n.cell === link.cell) ?? (own.length === 1 ? own[0] : undefined)
}

// An offset alone can point to an identical phrase after surrounding text was
// edited. Guard the whole paragraph without storing a second copy of its prose.
function fingerprint(text: string) {
  let h = 2166136261
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619)
  return h
}

function matches(link: TextLink, text: string | undefined) {
  return text !== undefined && fingerprint(text) === link.fingerprint && text.startsWith(phrase(link.rule, link.value), link.start)
}

/** Finds a link's words again after an edit elsewhere in its paragraph. Undo and rewording change the words themselves. */
function follow(link: TextLink, text: string) {
  const words = phrase(link.rule, link.value)
  const at = text.indexOf(words)
  if (at < 0 || text.indexOf(words, at + 1) >= 0 || /[\p{L}\p{N}]/u.test((text[at - 1] ?? '') + (text[at + words.length] ?? ''))) return false
  link.start = at
  link.fingerprint = fingerprint(text)
  return true
}

function replace(editor: TextEditor, links: TextLink[], link: TextLink, paragraph: string, expected: string, value: number) {
  const next = phrase(link.rule, value)
  if (next !== expected) {
    if ('finishProgressive' in editor) editor.finishProgressive()
    if (!editor.doc.rewriteLinkedText(link.key, link.start, expected, next)) return false
    editor.refresh()
    const after = paragraph.slice(0, link.start) + next + paragraph.slice(link.start + expected.length)
    const before = link.fingerprint
    const stamp = fingerprint(after)
    for (const other of links) {
      if (other.key !== link.key || other.fingerprint !== before) continue
      if (other.start > link.start) other.start += next.length - expected.length
      other.fingerprint = stamp
    }
    link.fingerprint = stamp
  }
  link.value = value
  return true
}

// What each workbook said when it opened. A document that loads after an edit
// still states the old value, and that is how it's recognised.
const opened = new WeakMap<SheetsEngine, Map<string, number>>()

/** Compressed size of the unvisited documents one workbook may load. Larger ones connect when they're first shown. */
const WAKE_BYTES = 16 * 1024 * 1024

/** Loads documents nobody has looked at yet, so the workbook on screen can keep them current too. */
export function useLivingWorkbook(tab: DocTab, engine: SheetsEngine, active: boolean) {
  const prefs = useDocumentGroups()
  const key = documentKey(tab)
  const labs = useSettings(s => s.labs)
  const on = labs.livingDocuments
  const related = useWorkspace(s => !on || leftOut(tab, labs) ? '' : s.tabs.filter(t => (t.kind === 'docx' || t.kind === 'pptx') && !isRemotePath(t.path)
    && !t.waiting && !leftOut(t, labs) && sameScope(prefs, key, documentKey(t))).map(t => t.id).join('\n'))
  useEffect(() => {
    if (on && !opened.has(engine)) {
      const numbers = numbersIn([{ tabId: tab.id, name: tab.title, path: tab.path, engine }])
      opened.set(engine, new Map(numbers.map(n => [cellId(n), n.value])))
    }
  }, [engine, on])
  useEffect(() => {
    if (!active || !related || isRemotePath(tab.path)) return
    let live = true
    void (async () => {
      let left = WAKE_BYTES
      for (const id of related.split('\n')) {
        const doc = useWorkspace.getState().tabs.find(t => t.id === id)
        if (!doc || getEditor(id)) continue
        const size = doc.bytes?.length ?? (doc.path ? (await pathStat(doc.path).catch(() => null))?.size : 0)
        if (!live) return
        if (size === undefined || size > left) continue
        left -= size
        wakeTab(id)
      }
    })()
    return () => { live = false }
  }, [active, related, prefs, key])
}

/** The most of a document and its workbooks to ask about at once. */
const MAX_NUMBERS = 400
const MAX_TEXT = 200_000
const MAX_CHECK = 120
const RETRY = 60_000

export function useLivingText(tab: DocTab, editor: TextEditor | null, books: OpenWorkbook[], onChange?: () => void) {
  const prefs = useDocumentGroups()
  const labs = useSettings(s => s.labs)
  const on = labs.livingDocuments
  const key = documentKey(tab)
  const current = useRef<TextLink[] | null>(null)
  const [links, setLinks] = useState<TextLink[]>([])
  const [loaded, setLoaded] = useState(0)
  const shared = useCollab(s => !!s[tab.id])
  const bookSharing = useCollab(s => books.map(b => s[b.tabId] ? '1' : '0').join(''))
  const without = useWorkspace(s => [tab.id, ...books.map(b => b.tabId)].filter(id => leftOut(s.tabs.find(t => t.id === id), labs)).join('\n'))
  /**
   * What Haiku has been asked: the paragraphs, for the cells there were. A paragraph is asked about
   * again only when it, its place or the headings change, so one put back by Undo stays as it is. Until the
   * first answer, the document still says what its file said (`fresh`).
   */
  const asked = useRef({ fresh: true, cells: '', text: new Set<string>(), twice: new Set<string>(), busy: false, again: false, retryAt: 0 })
  const timer = useRef<{ at: number; id: ReturnType<typeof setTimeout> }>(undefined)
  const reset = () => { current.current = null }
  const load = (items: TextLink[]) => {
    current.current = items
    asked.current = { fresh: true, cells: '', text: new Set(), twice: new Set(), busy: false, again: false, retryAt: 0 }
    setLinks(items)
    setLoaded(v => v + 1)
  }

  const inScope = (workbooks: OpenWorkbook[]) => {
    if (!on || !editor || editor.disposed || !current.current || shared || isRemotePath(tab.path)) return []
    const scope = useDocumentGroups.getState()
    const { tabs } = useWorkspace.getState()
    const { labs } = useSettings.getState()
    const hasPassword = (id: string) => leftOut(tabs.find(t => t.id === id), labs)
    if (hasPassword(tab.id)) return []
    return workbooks.filter(book => !book.engine.disposed && !hasPassword(book.tabId) && !isRemotePath(book.path) && !useCollab.getState()[book.tabId]
      && sameScope(scope, key, documentKey({ id: book.tabId, path: book.path })))
  }

  // Reading a file never dirties it just to remember a link.
  // A real rewrite is saved together with its addresses and phrasing.
  const refresh = (workbooks: OpenWorkbook[], rewrite: boolean) => {
    const eligible = inScope(workbooks)
    if (!eligible.length || !current.current?.length || !editor) return
    const numbers = numbersIn(eligible)
    const next = current.current.map(link => ({ ...link }))
    let changed = false
    for (const link of next) {
      const source = locate(link, numbers)
      if (!source) continue
      const text = editor.doc.linkedParagraph(link.key)
      if (text === undefined || (!matches(link, text) && !follow(link, text))) continue
      link.cell = source.cell
      if (source.book.path && !link.workbookPath) {
        link.workbookPath = source.book.path
        link.workbookName = source.book.name
      }
      if (source.value !== link.value && rewrite) {
        if (!replace(editor, next, link, text, phrase(link.rule, link.value), source.value)) continue
        asked.current.text.add(paragraphId(link.key, text)).add(paragraphId(link.key, editor.doc.linkedParagraph(link.key) ?? ''))
        changed = true
      }
    }
    current.current = next
    if (changed || JSON.stringify(links) !== JSON.stringify(next)) setLinks(next)
    if (changed) onChange?.()
  }

  const read = async (workbooks: OpenWorkbook[]) => {
    const state = asked.current
    if (state.busy) {
      state.again = true
      return
    }
    const eligible = inScope(workbooks)
    if (!eligible.length || !editor || !current.current) return
    if (Date.now() < state.retryAt) return later(workbooks, state.retryAt - Date.now())
    const all = numbersIn(eligible)
    const numbers = all.slice(0, MAX_NUMBERS)
    if (!numbers.length) return
    const cells = JSON.stringify(numbers.map(n => [n.book.tabId, cellId(n), n.label]).sort())
    if (state.cells !== cells) {
      state.cells = cells
      state.text.clear()
      state.twice.clear()
    }
    let room = MAX_TEXT
    const paragraphs = (JSON.parse(editor.doc.livingParagraphs()) as [string, string][]).filter(([, text]) => (room -= text.length) > 0)
    // One whose workbook isn't open still works: it waits.
    const works = (link: TextLink, text: string | undefined) => matches(link, text) && (!sourceOf(link, eligible) || !!locate(link, all))
    const check = paragraphs.flatMap(([at, text], i) => state.text.has(paragraphId(at, text)) || !/\p{L}/u.test(text) ? [] : [i])
    const { fresh } = state
    if (!check.length) {
      state.fresh = false
      return
    }
    for (const i of check) state.text.add(paragraphId(...paragraphs[i]))
    const before = current.current
    const sent = numbers.map(n => {
      const was = fresh ? opened.get(n.book.engine)?.get(cellId(n)) : undefined
      return { ...n, opened: was === n.value ? undefined : was }
    })
    const question: Question = {
      numbers: sent.map((n, id) => ({
        id, where: `${n.book.name} › ${n.sheet}!${n.cell}`, value: n.value, shown: n.shown,
        ...(n.row && { row: n.row }), ...(n.column && { column: n.column }), ...(n.opened !== undefined && { opened: n.opened }),
      })),
      text: paragraphs.map(([, text], i) => [i, text]),
      check: [],
    }
    state.busy = true
    // Failed or to be asked again: what the file said when it opened still counts.
    let unfinished = false
    const parts = Array.from({ length: Math.ceil(check.length / MAX_CHECK) }, (_, i) => check.slice(i * MAX_CHECK, (i + 1) * MAX_CHECK))
    const replies = await Promise.all(parts.map(part => askHaiku({
      ...question,
      check: part,
      earlier: before.flatMap(l => {
        const text = part.find(i => paragraphs[i][0] === l.key && !matches(l, paragraphs[i][1]))
        return text === undefined ? [] : [{ text, wording: l.rule }]
      }),
    }).then(answers => {
      const wanted = new Set(part)
      return answers.filter(a => wanted.has(a.text))
    }).catch(() => {
      // Asked again after a while, or when they next change something.
      for (const i of part) state.text.delete(paragraphId(...paragraphs[i]))
      state.retryAt = Date.now() + RETRY
      unfinished = true
      return [] as Answer[]
    })))
    state.busy = false
    // The file was read again, or closed, meanwhile.
    if (asked.current !== state || editor.disposed || !current.current) return
    const next = current.current.map(link => ({ ...link }))
    const now = JSON.parse(editor.doc.livingParagraphs()) as [string, string][]
    const cleared = new Set<string>()
    for (const answer of replies.flat()) {
      const source = sent[answer.number]
      const [at, text] = paragraphs[answer.text]
      if (!source) continue
      const start = text.indexOf(answer.quote)
      const { threshold, above, one, equal, below } = answer
      const rule: Phrasing = { threshold, above, one, equal, below }
      // It has to give back the words that are there now, or it isn't trusted with other values.
      const value = [source.value, source.opened].find(v => v !== undefined && phrase(rule, v) === answer.quote)
      if (start < 0 || text.indexOf(answer.quote, start + 1) >= 0 || value === undefined) {
        // A slip in copying the sentence. It usually gets it right the second time.
        const id = paragraphId(at, text)
        if (!state.twice.has(id)) {
          state.twice.add(id)
          state.text.delete(id)
          unfinished = true
        }
        continue
      }
      const same = now.filter(p => p[1] === text)
      let place = (same.find(p => p[0] === at) ?? (same.length === 1 ? same[0] : undefined))?.[0]
      if (place === undefined) {
        // They typed in it while Haiku was reading.
        state.text.delete(paragraphId(at, text))
        continue
      }
      if ('pinLinkedSlide' in editor.doc) place = editor.doc.pinLinkedSlide(place)
      if (!place) continue
      if (!cleared.has(place)) {
        cleared.add(place)
        for (let i = next.length - 1; i >= 0; i--) if (next[i].key === place && !works(next[i], text)) next.splice(i, 1)
      }
      const end = start + answer.quote.length
      if (next.some(l => l.key === place && l.start < end && l.start + phrase(l.rule, l.value).length > start)) continue
      const { book, sheet, cell, label } = source
      next.push({
        id: crypto.randomUUID(), workbookName: book.name, workbookPath: book.path, tab: book.tabId,
        sheet, cell, label, key: place, start, value, rule, fingerprint: fingerprint(text),
      })
    }
    current.current = next
    setLinks(next)
    // The numbers may have changed while Haiku was reading.
    latest.current.refresh(latest.current.books, true)
    state.fresh = fresh && unfinished
    if (state.again || unfinished) {
      state.again = false
      later(latest.current.books, Math.max(1500, state.retryAt - Date.now()))
    }
  }
  // Typing puts the next look off until it stops. Nothing else puts off one that's due sooner.
  const later = (workbooks: OpenWorkbook[], delay: number, typing = false) => {
    const at = Date.now() + delay
    if (!typing && timer.current && timer.current.at <= at) return
    clearTimeout(timer.current?.id)
    timer.current = { at, id: setTimeout(() => {
      timer.current = undefined
      void latest.current.read(workbooks)
    }, delay) }
  }

  const latest = useRef({ refresh, read, books })
  latest.current = { refresh, read, books }
  useEffect(() => {
    if (!on || !editor || editor.disposed) return
    latest.current.refresh(books, true)
    if (!books.length) return
    // Files opened together arrive one after another.
    later(books, 500)
    let revision = editor.editRevision
    let settle: ReturnType<typeof setTimeout> | undefined
    const off = editor.subscribe(() => {
      if (revision === editor.editRevision) return
      revision = editor.editRevision
      clearTimeout(settle)
      settle = setTimeout(() => latest.current.refresh(books, false), 300)
      later(books, 1500, true)
    })
    return () => {
      off()
      clearTimeout(settle)
      clearTimeout(timer.current?.id)
      timer.current = undefined
    }
  }, [editor, books, loaded, prefs, key, shared, bookSharing, without, on])
  return {
    links, load, reset,
    refresh: (workbooks: OpenWorkbook[]) => {
      // Its caller can hold one from before the feature was turned on.
      if (!useSettings.getState().labs.livingDocuments) return
      latest.current.refresh(workbooks, true)
      // New cells or headings are worth another look. New values alone aren't (read).
      later(workbooks, 4000)
    },
    snapshot: () => current.current ?? [],
  }
}
