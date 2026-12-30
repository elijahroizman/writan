import { ExternalLink } from 'lucide-react'
import { memo, useEffect, useRef, useState } from 'react'
import { Button, Section, TextField } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { CellLink, SheetsEngine } from '../../engine/sheets/engine'
import { UrlField } from '../UrlField'

/** The inspector's Link section: where the picked cell goes. `asked` goes up when someone asks to add or change it. */
export const LinkSection = memo(function LinkSection({ engine, asked, onCancel, onOpen, onSet }: { engine: SheetsEngine; asked: number; /** With tabs, puts away the field for a link that was asked for. */ onCancel?: () => void; onOpen: (link: CellLink) => void; onSet: (address: string | null) => void }) {
  const { link, at } = useEngineSelector(
    engine,
    (e) => ({ link: e.cell?.link ?? null, at: `${e.state.sheet}:${e.state.focus.join()}` }),
    { link: null as CellLink | null, at: '' },
  )
  const box = useRef<HTMLDivElement>(null)
  // The cell one was last asked for on.
  const last = useRef({ asked: 0, at: '' })
  if (last.current.asked !== asked) last.current = { asked, at }
  useEffect(() => {
    if (asked) box.current?.querySelector('input')?.focus()
  }, [asked])
  return (
    <div ref={box} onKeyDown={(e) => e.key === 'Escape' && asked && onCancel?.()}>
    {/* Open for a cell with a link, and when one is asked for. */}
    <Section key={`${!!link}:${asked}`} title="Link" collapsible={!onCancel} defaultOpen={!!onCancel || !!link || last.current.at === at}>
      {link && (
        <Button onClick={() => onOpen(link)}>
          <ExternalLink size={14} /> Open link
        </Button>
      )}
      {link?.formula ? (
        <p className="ed-empty">{link.address}</p>
      ) : (
        <UrlField
          key={at}
          initial={link?.address ?? ''}
          placeholder="https:// or Sheet2!A1"
          submitLabel={link ? 'Update' : 'Add link'}
          onSubmit={(value) => onSet(value)}
          onClear={() => onSet(null)}
          onCancel={link ? undefined : onCancel}
        />
      )}
      {link && !link.formula && (
        <TipField key={`${at}:${link.address}:${link.tip ?? ''}`} engine={engine} tip={link.tip ?? ''} />
      )}
    </Section>
    </div>
  )
})

/** What the picked cell's link says when the pointer rests on it. It's saved when the field is left, also for another cell. */
function TipField({ engine, tip }: { engine: SheetsEngine; tip: string }) {
  const typed = useRef(tip)
  const saved = useRef(tip)
  const [cell] = useState(() => ({ sheet: engine.state.sheet, row: engine.state.focus[0], col: engine.state.focus[1] }))
  const save = () => {
    const text = typed.current.trim()
    if (text === saved.current || engine.disposed) return
    saved.current = text
    engine.afterCommands(() => engine.run({ cmd: 'linkTip', ...cell, tip: text }))
  }
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => save, [])
  return (
    <TextField
      label="Tip"
      title="Shows when the pointer rests on the cell"
      maxLength={255}
      defaultValue={tip}
      onChange={(e) => (typed.current = e.currentTarget.value)}
      onBlur={save}
      onKeyDown={(e) => {
        if (e.key === 'Escape') e.currentTarget.value = typed.current = tip
        if (e.key === 'Enter' || e.key === 'Escape') e.currentTarget.blur()
      }}
    />
  )
}
