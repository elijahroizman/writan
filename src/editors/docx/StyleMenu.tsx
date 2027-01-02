// The menu beside the inspector's Style list: making, changing, matching and deleting styles.

import { MoreHorizontal } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'
import { IconButton, PopoverMenu } from '../../components/ui'
import type { StyleDraft, StyleOption } from '../../engine/word/engine'
import { useDocxEditor } from '../../engine/word/react'
import { CANT_LOAD, showError } from '../../lib/platform'

const StyleDialog = lazy(() => import('./StyleDialog').then((m) => ({ default: m.StyleDialog })))

const FIRST = ['Normal', 'Title', 'Subtitle', 'Heading 1', 'Heading 2', 'Heading 3', 'Quote']

/** The most useful styles first, and the rest by name. */
export function sortStyles(styles: StyleOption[]): StyleOption[] {
  const at = (s: StyleOption) => (FIRST.indexOf(s.name) + 1 || 99)
  return [...styles].sort((a, b) => at(a) - at(b) || a.name.localeCompare(b.name))
}

export function StyleMenu({ value, options }: { value: string | null; options: StyleOption[] }) {
  const editor = useDocxEditor()
  const [menu, setMenu] = useState<{ x: number; y: number; align: 'end'; opener: HTMLElement } | null>(null)
  /** The style the dialog changes, or null for a new one. */
  const [dialog, setDialog] = useState<{ id: string | null } | null>(null)
  const current = options.find((o) => o.styleId === value)
  // The code for these comes with the first of them. By then the document may be closed, or something else
  // selected, which only what goes by the selection minds.
  const ready = async (then: () => void, bySelection = false) => {
    if (!editor) return
    const at = editor.doc.selection()
    try {
      await editor.loadCommands()
    } catch {
      return showError(CANT_LOAD, 'Writan couldn’t load what changes styles')
    }
    if (!editor.disposed && !(bySelection && editor.doc.selection() !== at)) then()
  }
  const change = (draft: StyleDraft) =>
    ready(() => {
      editor?.run({ cmd: 'saveStyle', draft })
      editor?.focus()
    }, !!draft.take)
  return (
    <>
      <IconButton
        label="Change styles"
        disabled={!editor}
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onClick={(e) => {
          void editor?.loadCommands().catch(() => {})
          const rect = e.currentTarget.getBoundingClientRect()
          setMenu({ x: rect.right, y: rect.bottom + 4, align: 'end', opener: e.currentTarget })
        }}
      >
        <MoreHorizontal size={15} />
      </IconButton>
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            { label: 'New style…', onSelect: () => ready(() => setDialog({ id: null })) },
            ...(current
              ? [
                  { label: 'Edit style…', onSelect: () => ready(() => setDialog({ id: current.styleId })) },
                  { label: 'Update to match selection', onSelect: () => change({ id: current.styleId, take: 'look' }) },
                ]
              : []),
            ...(current?.custom ? [{ label: 'Delete style', danger: true, separatorBefore: true, onSelect: () => change({ id: current.styleId, delete: true }) }] : []),
          ]}
        />
      )}
      {dialog && editor && (
        <Suspense fallback={null}>
          <StyleDialog
            editor={editor}
            id={dialog.id}
            options={options}
            onClose={() => {
              setDialog(null)
              editor.focus()
            }}
          />
        </Suspense>
      )}
    </>
  )
}
