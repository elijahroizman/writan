import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { openSearchPanel, search, searchKeymap } from '@codemirror/search'
import { syntaxTree } from '@codemirror/language'
import type { EditorState, Extension } from '@codemirror/state'
import { drawSelection, EditorView, highlightActiveLine, keymap, placeholder } from '@codemirror/view'
import type { ProseMask } from './cmSpelling'
import { spellcheck } from './cmSpelling'
import { ownSpelling, spellingService } from './spelling'

/**
 * Standard prose editor extensions shared by the Markdown and plain-text editors. `prose` leaves
 * what isn't prose out of spell checking where Writan checks it itself (Linux). `code` is for a file
 * that isn't prose at all, which nothing checks or corrects.
 */
export function baseCodeMirrorExtensions(placeholderText = 'Start typing…', prose?: ProseMask, code = false): Extension[] {
  return [
    ownSpelling() && !code ? spellcheck(spellingService, prose) : [],
    history(),
    drawSelection(),
    highlightActiveLine(),
    search({ top: true }),
    keymap.of([...defaultKeymap, ...historyKeymap, ...searchKeymap, indentWithTab]),
    EditorView.lineWrapping,
    placeholder(placeholderText),
    EditorView.contentAttributes.of(code ? { spellcheck: 'false', autocorrect: 'off', autocapitalize: 'off' } : { spellcheck: 'true', autocorrect: 'on', autocapitalize: 'sentences' }),
  ]
}

/** Open CodeMirror's search panel at its replace field (at the find field while that's empty). */
export function focusReplace(view: EditorView) {
  openSearchPanel(view)
  const panel = view.dom.querySelector('.cm-search')
  const find = panel?.querySelector<HTMLInputElement>('input[name=search]')
  const replace = panel?.querySelector<HTMLInputElement>('input[name=replace]')
  const field = find?.value ? replace : find
  field?.focus()
  field?.select()
}

/** Markdown's code, addresses and HTML, which spelling leaves alone. */
const NOT_PROSE = new Set(['FencedCode', 'CodeBlock', 'InlineCode', 'URL', 'Autolink', 'HTMLBlock', 'HTMLTag', 'CommentBlock', 'Comment', 'ProcessingInstructionBlock', 'LinkLabel'])

/** Markdown's text from `from` to `to`, with code, addresses and HTML blanked out for spelling. */
export function markdownProse(state: EditorState, from: number, to: number): string {
  const chars = state.doc.sliceString(from, to).split('')
  syntaxTree(state).iterate({
    from,
    to,
    enter: (node) => {
      if (!NOT_PROSE.has(node.name)) return
      for (let i = Math.max(node.from, from); i < Math.min(node.to, to); i++) if (chars[i - from] !== '\n') chars[i - from] = ' '
      return false
    },
  })
  return chars.join('')
}
