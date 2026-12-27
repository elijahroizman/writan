// The inspector's Multilevel list button: Word's ways to number a list's levels, and a dialog for one's own.

import { Hash, ListRestart, ListStart, ListTree, Pencil, Plus } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'
import { IconButton, PopoverMenu } from '../../components/ui'
import type { LevelDraft, ListLook, ListStyle, StyleOption } from '../../engine/word/engine'
import { useDocxEditor, useEditorCommand, useWordSelector } from '../../engine/word/react'
import { showError } from '../../lib/platform'
import { headings, PRESETS } from './lists'

const ListDialog = lazy(() => import('./ListDialog').then((m) => ({ default: m.ListDialog })))
const NumberDialog = lazy(() => import('./ListDialog').then((m) => ({ default: m.NumberDialog })))

export function ListMenu() {
  const editor = useDocxEditor()
  const inList = useWordSelector((e) => e.state.list, null)
  const { isEnabled } = useEditorCommand('list.numbered')
  const [menu, setMenu] = useState<{ x: number; y: number; opener: HTMLElement } | null>(null)
  const [dialog, setDialog] = useState<'list' | 'number' | null>(null)
  const [named, setNamed] = useState<ListStyle[]>([])
  const styles = () => (editor ? (JSON.parse(editor.doc.styleOptions()) as StyleOption[]) : [])
  // As with styles, the code comes with the first use, and then only for what was selected.
  const ready = async (then: () => void) => {
    if (!editor) return
    const at = editor.doc.selection()
    try {
      await editor.loadCommands()
    } catch {
      return showError('Check your internet connection and try again.', 'Writan couldn’t load what numbers lists')
    }
    if (!editor.disposed && editor.doc.selection() === at) then()
  }
  const number = (levels: LevelDraft[]) =>
    void ready(() => {
      // Numbering the headings leaves a list of other paragraphs as it is.
      const now = JSON.parse(editor?.doc.listLook() ?? 'null') as ListLook | null
      const linked = (all: LevelDraft[] = []) => all.some((l) => l.style)
      editor?.run({ cmd: 'saveList', draft: { new: linked(levels) && !linked(now?.levels), levels } })
      editor?.focus()
    })
  const change = (cmd: { cmd: string; [key: string]: unknown }) =>
    void ready(() => {
      editor?.run(cmd)
      editor?.focus()
    })
  const close = () => {
    setDialog(null)
    editor?.focus()
  }
  return (
    <>
      <IconButton
        label="Multilevel list"
        disabled={!isEnabled}
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onClick={(e) => {
          // The document's list styles come with that code.
          void editor?.loadCommands().then(() => !editor.disposed && setNamed(JSON.parse(editor.doc.listStyles() ?? '[]') as ListStyle[]), () => {})
          const rect = e.currentTarget.getBoundingClientRect()
          setMenu({ x: rect.left, y: rect.bottom + 4, opener: e.currentTarget })
        }}
      >
        <ListTree size={15} />
      </IconButton>
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            ...PRESETS.map(({ label, levels }) => ({ label, onSelect: () => number(levels) })),
            { label: '1  Heading 1,  1.1  Heading 2', onSelect: () => number(headings(styles())) },
            ...named.map((s, i) => ({ label: s.name, separatorBefore: !i, onSelect: () => change({ cmd: 'saveList', draft: { style: s.id } }) })),
            ...(inList === 'numbered'
              ? [
                  { label: 'Restart at 1', icon: <ListRestart size={14} />, separatorBefore: true, onSelect: () => change({ cmd: 'restartList', at: 1 }) },
                  { label: 'Continue previous list', icon: <ListStart size={14} />, onSelect: () => change({ cmd: 'restartList' }) },
                  { label: 'Set number…', icon: <Hash size={14} />, onSelect: () => void ready(() => setDialog('number')) },
                ]
              : []),
            { label: inList ? 'Edit list…' : 'New list…', icon: inList ? <Pencil size={14} /> : <Plus size={14} />, separatorBefore: true, onSelect: () => void ready(() => setDialog('list')) },
          ]}
        />
      )}
      {dialog && editor && (
        <Suspense fallback={null}>{dialog === 'list' ? <ListDialog editor={editor} styles={styles()} onClose={close} /> : <NumberDialog editor={editor} onClose={close} />}</Suspense>
      )}
    </>
  )
}
