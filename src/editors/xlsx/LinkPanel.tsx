import { ExternalLink } from 'lucide-react'
import { memo, useEffect, useRef } from 'react'
import { Button, Section } from '../../components/ui'
import { useEngineSelector } from '../../engine/selector'
import type { CellLink, SheetsEngine } from '../../engine/sheets/engine'
import { UrlField } from '../UrlField'

/** The inspector's Link section: where the picked cell goes. `asked` goes up when someone asks to add or change it. */
export const LinkSection = memo(function LinkSection({ engine, asked, onOpen, onSet }: { engine: SheetsEngine; asked: number; onOpen: (link: CellLink) => void; onSet: (address: string | null) => void }) {
  const { link, at, csv } = useEngineSelector(
    engine,
    (e) => ({ link: e.cell?.link ?? null, at: `${e.state.sheet}:${e.state.focus.join()}`, csv: e.state.csv }),
    { link: null as CellLink | null, at: '', csv: false },
  )
  const box = useRef<HTMLDivElement>(null)
  // The cell one was last asked for on.
  const last = useRef({ asked: 0, at: '' })
  if (last.current.asked !== asked) last.current = { asked, at }
  useEffect(() => {
    if (asked) box.current?.querySelector('input')?.focus()
  }, [asked])
  if (csv) return null
  return (
    <div ref={box}>
    {/* Open for a cell with a link, and when one is asked for. */}
    <Section key={`${!!link}:${asked}`} title="Link" collapsible defaultOpen={!!link || last.current.at === at}>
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
        />
      )}
    </Section>
    </div>
  )
})
