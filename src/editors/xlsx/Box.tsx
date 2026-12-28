import type { ReactNode } from 'react'
import { Button, Modal } from '../../components/ui'

/** The frame of the Excel editor's dialogs. `stays` leaves it open for `onOk` to close. */
export function Box({ title, ok, ready = true, stays, onOk, onClose, more, children }: { title: string; ok: string; ready?: boolean; stays?: boolean; onOk: () => void; onClose: () => void; more?: ReactNode; children: ReactNode }) {
  const go = () => {
    if (!ready) return
    if (!stays) onClose()
    onOk()
  }
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <div
        className="sort-dialog pivot-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.target as Element).matches('input:not([type="checkbox"])')) go()
          if (e.key !== 'Escape' && e.key !== 'Tab') e.stopPropagation()
        }}
      >
        <h2>{title}</h2>
        {children}
        <div className="filter-buttons">
          {more}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={!ready} onClick={go}>
            {ok}
          </Button>
        </div>
      </div>
    </Modal>
  )
}
