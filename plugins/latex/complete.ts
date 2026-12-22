// Suggestions while typing LaTeX, like VS Code's: `\` lists the commands, `\begin{` and `\end{`
// the environments, `\ref{` (and the other reference commands) the labels in every file of the
// document, and `\cite{` its bibliography's keys, with their titles.
// Picking a command with arguments puts the cursor in the first; Tab moves to the next.

import type { Completion, CompletionContext, CompletionResult } from '@codemirror/autocomplete'
import { acceptCompletion, autocompletion, snippet, startCompletion } from '@codemirror/autocomplete'
import { Prec } from '@codemirror/state'
import type { Extension, Text } from '@codemirror/state'
import type { EditorView } from '@codemirror/view'
import { keymap } from '@codemirror/view'
import type { TexService } from '../../src/plugins/api'
import type { LatexCommand, LatexEnvironment } from './commands'
import { LATEX_COMMANDS, LATEX_ENVIRONMENTS } from './commands'

/** The arguments as CodeMirror snippet text: each `{}` and `<>` becomes a field. */
export function snippetArgs(args: string) {
  return args.replace(/\{\}/g, '{$${}}').replace(/<>/g, '$${}')
}

/** Commands people reach for most come first when nothing narrows the list. */
const COMMON = new Set(['\\begin', '\\section', '\\subsection', '\\textbf', '\\textit', '\\emph', '\\item', '\\frac', '\\label', '\\ref', '\\cite', '\\usepackage', '\\includegraphics', '\\caption', '\\documentclass'])

function commandOption(c: LatexCommand): Completion {
  // Listed as written, `\frac{}{}`, so what's typed so far shows matched in it.
  const base: Completion = { label: c.name + c.args.replace(/<>/g, ''), boost: COMMON.has(c.name) ? 2 : 0 }
  // \begin opens the environment list in its braces.
  if (c.name === '\\begin') {
    return {
      ...base,
      apply: (view: EditorView, _completion: Completion, from: number, to: number) => {
        view.dispatch({ changes: { from, to, insert: '\\begin{}' }, selection: { anchor: from + 7 }, userEvent: 'input.complete' })
        startCompletion(view)
      },
    }
  }
  if (!c.args) return { ...base, apply: c.name }
  return { ...base, apply: snippet(c.name + snippetArgs(c.args)) }
}

function environmentOption(e: LatexEnvironment, closing: boolean, indent: string): Completion {
  return {
    label: e.name,
    apply: closing
      ? (view, _c, from, to) => {
          const close = view.state.sliceDoc(to, to + 1) === '}' ? 1 : 0
          view.dispatch({ changes: { from, to: to + close, insert: `${e.name}}` }, selection: { anchor: from + e.name.length + 1 }, userEvent: 'input.complete' })
        }
      : (view, _c, from, to) => {
          // The closing brace already there (from \begin{}) is replaced, not doubled.
          const close = view.state.sliceDoc(to, to + 1) === '}' ? 1 : 0
          const inner = indent + '  '
          const lines = (e.body || '').split('\n').map((l) => inner + l)
          let body = lines.join('\n')
          let cursor = body.indexOf('@')
          if (cursor >= 0) body = body.slice(0, cursor) + body.slice(cursor + 1)
          else cursor = inner.length
          const head = `${e.name}}${e.after}\n`
          const insert = `${head}${body}\n${indent}\\end{${e.name}}`
          view.dispatch({ changes: { from, to: to + close, insert }, selection: { anchor: from + head.length + cursor }, userEvent: 'input.complete' })
        },
  }
}

const COMMAND_OPTIONS = LATEX_COMMANDS.map(commandOption)
const KNOWN = new Set(LATEX_COMMANDS.map((c) => c.name))

interface DocSymbols {
  labels?: Completion[]
  cites?: Completion[]
  ownCommands?: Completion[]
}

/** Cached document-wide completion symbols keyed by CodeMirror's immutable Text tree. */
const docSymbolsCache = new WeakMap<Text, DocSymbols>()

function symbolsFor(doc: Text): DocSymbols {
  let cached = docSymbolsCache.get(doc)
  if (!cached) {
    cached = {}
    docSymbolsCache.set(doc, cached)
  }
  return cached
}

/** Commands the document defines itself (\newcommand, \def, \DeclareMathOperator), cached per doc revision. */
function ownCommandsFor(doc: Text): Completion[] {
  const cache = symbolsFor(doc)
  if (cache.ownCommands) return cache.ownCommands
  const out = new Map<string, Completion>()
  const text = doc.toString()
  const re = /\\(?:(?:re)?newcommand\*?|providecommand\*?|DeclareMathOperator\*?|def|let)\s*\{?\s*(\\[a-zA-Z@]+)/g
  for (let m = re.exec(text); m; m = re.exec(text)) {
    const name = m[1]
    if (KNOWN.has(name) || out.has(name)) continue
    out.set(name, { label: name })
  }
  cache.ownCommands = [...out.values()]
  return cache.ownCommands
}

function labelsFor(doc: Text): Completion[] {
  const cache = symbolsFor(doc)
  if (cache.labels) return cache.labels
  const names = new Set<string>()
  const re = /\\label\{([^}]+)\}/g
  const iter = doc.iterLines()
  while (!iter.next().done) {
    const line = iter.value
    if (!line.includes('\\label')) continue
    re.lastIndex = 0
    for (let m = re.exec(line); m; m = re.exec(line)) names.add(m[1])
  }
  cache.labels = [...names].map((n) => ({ label: n }))
  return cache.labels
}

function citesFor(doc: Text): Completion[] {
  const cache = symbolsFor(doc)
  if (cache.cites) return cache.cites
  const keys = new Set<string>()
  const re = /\\bibitem(?:\[[^\]]*\])?\{([^}]+)\}/g
  const iter = doc.iterLines()
  while (!iter.next().done) {
    const line = iter.value
    if (!line.includes('\\bibitem')) continue
    re.lastIndex = 0
    for (let m = re.exec(line); m; m = re.exec(line)) keys.add(m[1])
  }
  cache.cites = [...keys].map((k) => ({ label: k }))
  return cache.cites
}

const LABEL_COMMANDS = /\\(?:ref|eqref|pageref|autoref|nameref|cref|Cref|vref)\{([^}\s]*)$/
const CITE_COMMANDS = /\\(?:cite|citep|citet|parencite|textcite|autocite|nocite)(?:\[[^\]]*\])*\{(?:[^}]*,)?\s*([^,}\s]*)$/

/** This file's labels or keys, and the ones the document's other files and bibliography add. */
function withOthers(own: Completion[], others: Completion[]): Completion[] {
  if (!others.length) return own
  const names = new Set(others.map((o) => o.label))
  return [...others, ...own.filter((o) => !names.has(o.label))]
}

type Symbols = TexService['symbols']

function latexCompletions(context: CompletionContext, symbols?: Symbols): CompletionResult | null | Promise<CompletionResult | null> {
  const line = context.state.doc.lineAt(context.pos)
  const before = line.text.slice(0, context.pos - line.from)
  // Nothing inside a comment.
  if (/(^|[^\\])(\\\\)*%/.test(before)) return null

  const env = /\\(begin|end)\{([a-zA-Z*]*)$/.exec(before)
  if (env) {
    const indent = /^\s*/.exec(line.text)![0]
    return {
      from: context.pos - env[2].length,
      options: LATEX_ENVIRONMENTS.map((e) => environmentOption(e, env[1] === 'end', indent)),
      validFor: /^[a-zA-Z*]*$/,
    }
  }

  const label = LABEL_COMMANDS.exec(before)
  const cite = label ? null : CITE_COMMANDS.exec(before)
  if (label || cite) {
    const { doc } = context.state
    const own = label ? labelsFor(doc) : citesFor(doc)
    const result = (options: Completion[]) =>
      options.length ? { from: context.pos - (label ?? cite)![1].length, options, validFor: label ? /^[^}\s]*$/ : /^[^,}\s]*$/ } : null
    if (!symbols) return result(own)
    // Read each time a list opens, so it has what was just added to another file.
    return symbols(doc.toString()).then(
      (all) => result(withOthers(own, all ? (label ? all.labels.map((l) => ({ label: l })) : all.cites.map((c) => ({ label: c.key, detail: c.title || undefined }))) : [])),
      () => result(own),
    )
  }

  const word = /\\[a-zA-Z@]*\*?$/.exec(before)
  if (!word) return null
  const from = context.pos - word[0].length
  // `\\` is a line break, not the start of a command.
  if (/(^|[^\\])(\\\\)+$/.test(before.slice(0, word.index + 1))) return null
  const own = ownCommandsFor(context.state.doc)
  return { from, options: own.length ? [...COMMAND_OPTIONS, ...own] : COMMAND_OPTIONS, validFor: /^\\[a-zA-Z@]*\*?$/ }
}

/** Suggestions as you type, Tab or Enter to pick one, styled like Writan's other lists. */
export function latexAutocomplete(symbols?: Symbols): Extension {
  return [
    autocompletion({
      override: [(context) => latexCompletions(context, symbols)],
      icons: false,
      tooltipClass: () => 'tex-complete',
      maxRenderedOptions: 400,
    }),
    // Tab picks the highlighted suggestion; with no list open it indents as before.
    Prec.highest(keymap.of([{ key: 'Tab', run: acceptCompletion }])),
  ]
}
