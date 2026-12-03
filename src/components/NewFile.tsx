import { X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { isMobile } from '../lib/platform'
import { useNewFile } from '../state/modals'
import { enabledKinds, usePlugins } from '../state/plugins'
import { useWorkspace } from '../state/workspace'
import { DocBadge, Kbd, Modal } from './ui'

export { useNewFile }

/**
 * A phone lists the kinds under the sheet's title, New, by their names alone: Document, Workbook,
 * Plain text. The computer keeps "New document".
 */
function phoneTitle(kind: string, title: string, hint: string): { title: string; hint: string } {
  if (kind === 'txt') return { title: 'Plain text', hint: 'Text (.txt)' }
  const bare = title.replace(/^New\s+/i, '')
  return { title: bare.charAt(0).toUpperCase() + bare.slice(1), hint }
}

/** ⌘N: pick the kind of file to create. Arrows and return, or the number beside it. */
export function NewFilePicker() {
  const enabled = usePlugins((s) => s.enabled)
  const items = enabledKinds(enabled)
    .filter((k) => k.create)
    .map((k) => ({
      id: k.id,
      kind: k.id,
      ...(isMobile ? phoneTitle(k.id, k.create!.title, k.create!.hint) : { title: k.create!.title, hint: k.create!.hint }),
      run: () => useWorkspace.getState().newDocument(k.id),
    }))
  const [index, setIndex] = useState(0)
  const list = useRef<HTMLDivElement>(null)
  const close = () => useNewFile.getState().setOpen(false)
  const pick = (item: (typeof items)[number]) => {
    close()
    item.run()
  }

  useEffect(() => {
    list.current?.focus()
  }, [])

  const stateRef = useRef({ items, index })
  stateRef.current = { items, index }

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const { items: listItems, index: idx } = stateRef.current
      const at = Number(e.key)
      if (e.key === 'Escape') close()
      else if (e.key === 'ArrowDown') setIndex((i) => (i + 1) % listItems.length)
      else if (e.key === 'ArrowUp') setIndex((i) => (i - 1 + listItems.length) % listItems.length)
      else if (e.key === 'Enter') pick(listItems[idx])
      else if (at >= 1 && at <= Math.min(9, listItems.length) && !e.metaKey && !e.ctrlKey) pick(listItems[at - 1])
      else return
      e.preventDefault()
      e.stopPropagation()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])

  return (
    <Modal placement="top" dim="light" layer="picker" onClose={close}>
      <div className="new-file" role="dialog" aria-modal="true" aria-label="New file">
        <h2>{isMobile ? 'New' : 'New file'}</h2>
        <div className="new-file-list" role="listbox" tabIndex={-1} ref={list} aria-activedescendant={`new-${items[index]?.id}`}>
          {items.map((k, i) => (
            <button
              key={k.id}
              id={`new-${k.id}`}
              type="button"
              role="option"
              aria-selected={i === index}
              className={`new-file-item ${i === index && !isMobile ? 'on' : ''}`}
              onMouseEnter={() => setIndex(i)}
              onClick={() => pick(k)}
            >
              <DocBadge kind={k.kind} size={isMobile ? 30 : 28} />
              <span className="new-file-text">
                <strong>{k.title}</strong>
                <span className="muted">{k.hint}</span>
              </span>
              {i < 9 && !isMobile && <Kbd keys={String(i + 1)} />}
            </button>
          ))}
        </div>
        {/* On a phone New is a sheet like the others, closed with the same X. */}
        {isMobile && (
          <button type="button" className="icon-btn share-close" aria-label="Close" onClick={close}>
            <X size={18} />
          </button>
        )}
      </div>
    </Modal>
  )
}
