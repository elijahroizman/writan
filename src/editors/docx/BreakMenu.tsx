// Section and column break menu button in the Insert section, kept separate from `PageLayout.tsx`
// so the full Page & Header/Footer inspector sections can be lazy-loaded.

import { SquareSplitVertical } from 'lucide-react'
import { useState } from 'react'
import { PopoverMenu } from '../../components/ui'
import { useDocxEditor, useWordSelector } from '../../engine/word/react'
import { Act } from '../blocks'
import { changeLayout } from './useCommands'

export const SECTION_STARTS = [
  { value: 'nextPage', label: 'New page' },
  { value: 'continuous', label: 'Same page' },
  { value: 'evenPage', label: 'Even page' },
  { value: 'oddPage', label: 'Odd page' },
]

/** Starts a new section, or column, at the caret. */
export function BreakMenu({ disabled }: { disabled: boolean }) {
  const editor = useDocxEditor()
  const inTable = useWordSelector((e) => !!e.state.table, false)
  const [menu, setMenu] = useState<{ x: number; y: number; opener: HTMLElement } | null>(null)
  return (
    <>
      <Act
        icon={<SquareSplitVertical size={15} />}
        label="Section break"
        disabled={disabled}
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onMouseDown={(e) => e.preventDefault()}
        onClick={(e) => {
          const rect = e.currentTarget.getBoundingClientRect()
          setMenu({ x: rect.left, y: rect.bottom + 4, opener: e.currentTarget })
        }}
      />
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            // A table is all in one section.
            ...SECTION_STARTS.map(({ value, label }) => ({ label, disabled: inTable, onSelect: () => changeLayout(editor, { change: 'break', start: value }) })),
            {
              label: 'Column break',
              separatorBefore: true,
              onSelect: () => {
                editor?.runAndReveal({ cmd: 'columnBreak' })
                editor?.focus()
              },
            },
          ]}
        />
      )}
    </>
  )
}
