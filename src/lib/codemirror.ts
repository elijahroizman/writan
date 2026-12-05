import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { openSearchPanel, search, searchKeymap } from '@codemirror/search'
import type { Extension } from '@codemirror/state'
import { drawSelection, EditorView, highlightActiveLine, keymap, placeholder } from '@codemirror/view'

/** Standard prose editor extensions shared by the Markdown and plain-text editors. */
export function baseCodeMirrorExtensions(placeholderText = 'Start typing…'): Extension[] {
  return [
    history(),
    drawSelection(),
    highlightActiveLine(),
    search({ top: true }),
    keymap.of([...defaultKeymap, ...historyKeymap, ...searchKeymap, indentWithTab]),
    EditorView.lineWrapping,
    placeholder(placeholderText),
    EditorView.contentAttributes.of({ spellcheck: 'true', autocorrect: 'on', autocapitalize: 'sentences' }),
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
