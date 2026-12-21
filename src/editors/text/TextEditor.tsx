import { redo, undo } from '@codemirror/commands'
import { openSearchPanel } from '@codemirror/search'
import type { Text } from '@codemirror/state'
import { EditorState } from '@codemirror/state'
import { EditorView } from '@codemirror/view'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { EditorProps } from '../../App'
import { CanvasBar, UndoRedoButtons, Workbench } from '../../components/Workbench'
import { baseCodeMirrorExtensions, focusReplace } from '../../lib/codemirror'
import { canAutoFocusEditor, registerActiveEditorFocus } from '../../lib/editorFocus'
import { TextFile } from '../../lib/textcodec'
import { registerEditor, useWorkspace } from '../../state/workspace'
import { documentReady } from '../../lib/analytics/documents'
import { schedulePrintCleanup } from '../../lib/print'
import { useTexJump } from '../../plugins/synctex'
import './text.css'

/** Plain .txt files: a wrapping text editor with nothing else around it. */
export default function TextEditor({ tab, active }: EditorProps) {
  // Keyed on loadId so releasing tab.bytes from the workspace store never recreates TextFile.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const file = useMemo(() => new TextFile(tab.bytes), [tab.loadId])
  const initial = file.text
  const savedDoc = useRef<Text | null>(null)
  const viewRef = useRef<EditorView | null>(null)
  const host = useRef<HTMLDivElement>(null)
  const markDirty = useWorkspace((s) => s.markDirty)
  const [cursor, setCursor] = useState({ line: 1, col: 1 })

  useEffect(() => {
    useWorkspace.getState().releaseTabBytes(tab.id, tab.loadId)
  }, [tab.id, tab.loadId])

  useEffect(() => {
    if (!host.current) return
    const view = new EditorView({
      parent: host.current,
      state: EditorState.create({
        doc: initial,
        extensions: [
          // A bibliography or a LaTeX package is code, not prose.
          ...baseCodeMirrorExtensions(undefined, undefined, /\.(bib|sty|cls)$/i.test(tab.path ?? '')),
          EditorView.updateListener.of((u) => {
            if (u.docChanged) {
              file.update(u.changes)
              const saved = savedDoc.current
              const isDirty = saved ? u.state.doc.length !== saved.length || !u.state.doc.eq(saved) : true
              markDirty(tab.id, isDirty)
            }
            if (u.docChanged || u.selectionSet) {
              const head = u.state.selection.main.head
              const line = u.state.doc.lineAt(head)
              const nextLine = line.number
              const nextCol = head - line.from + 1
              setCursor((prev) => (prev.line === nextLine && prev.col === nextCol ? prev : { line: nextLine, col: nextCol }))
            }
          }),
        ],
      }),
    })
    savedDoc.current = view.state.doc
    viewRef.current = view
    documentReady(tab.id)
    return () => {
      view.destroy()
      viewRef.current = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    if (!active) return
    const focus = () => viewRef.current?.focus()
    if (canAutoFocusEditor()) focus()
    return registerActiveEditorFocus(focus)
  }, [active])

  // An error in a LaTeX document's bibliography or package opens it at the line.
  const jump = useTexJump((s) => (s.jump?.id === tab.id ? s.jump : null))
  useEffect(() => {
    const view = viewRef.current
    if (!jump || !active || !view || !('line' in jump)) return
    const at = view.state.doc.line(Math.min(jump.line, view.state.doc.lines)).from
    view.dispatch({ selection: { anchor: at }, effects: EditorView.scrollIntoView(at, { y: 'center' }) })
    view.focus()
    useTexJump.setState({ jump: null })
  }, [jump, active])

  useEffect(
    () =>
      registerEditor(tab.id, {
        getBytes: async () => file.getBytes(),
        getRevision: () => file.revision,
        markSaved: () => {
          if (viewRef.current) savedDoc.current = viewRef.current.state.doc
        },
        preview: async () => (await import('../../lib/previews/draw')).textPreview(viewRef.current?.state.doc.sliceString(0, 6000) ?? initial),
        find: () => viewRef.current && openSearchPanel(viewRef.current),
        replace: () => viewRef.current && focusReplace(viewRef.current),
        print: async () => {
          const root = document.getElementById('print-root')!
          root.innerHTML = ''
          const pre = document.createElement('pre')
          pre.className = 'txt-print'
          pre.textContent = currentText(viewRef.current)
          root.appendChild(pre)
          schedulePrintCleanup()
          window.print()
        },
      }),
    [tab.id, file],
  )

  const run = (command: (view: EditorView) => boolean) => {
    const view = viewRef.current
    if (!view) return
    command(view)
    view.focus()
  }

  return (
    <Workbench tab={tab}>
      <div className="txt-editor" ref={host} />
      <CanvasBar>
        <UndoRedoButtons keepFocus onUndo={() => run(undo)} onRedo={() => run(redo)} />
        <span className="sep" />
        <span className="readout">
          Line {cursor.line}, column {cursor.col}
        </span>
      </CanvasBar>
    </Workbench>
  )
}

function currentText(view: EditorView | null) {
  return view?.state.doc.toString() ?? ''
}
