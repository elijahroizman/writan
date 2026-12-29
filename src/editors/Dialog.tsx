import '../components/share.css'
import { type ReactNode, useId } from 'react'
import { Button, Modal } from '../components/ui'

/** The frame of the Office editors' dialogs: a title, the fields, and what to do with them. */
export function Dialog({ title, hint, children, onClose, onSave, onRemove, save, ready = true, size = '', columns, more, cancel = true, enter = true, ownKeys }: {
  title: string
  hint?: string
  children: ReactNode
  onClose: () => void
  onSave: () => void
  onRemove?: () => void
  save: string
  ready?: boolean
  size?: '' | 'medium' | 'wide' | 'large'
  /** Lays the fields out in two columns. */
  columns?: boolean
  /** Other buttons, before Cancel. */
  more?: ReactNode
  /** Without it, what's changed has been already. */
  cancel?: boolean
  /** Whether Enter in a field saves. */
  enter?: boolean
  /** Keeps what's typed from the editor under it. */
  ownKeys?: boolean
}) {
  const id = useId()
  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className={`dialog style-dialog ${size}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={id}
        onKeyDown={(e) => {
          if (!enter && e.key === 'Enter' && e.target instanceof HTMLInputElement) e.preventDefault()
          if (ownKeys && e.key !== 'Escape' && e.key !== 'Tab') e.stopPropagation()
        }}
        onSubmit={(e) => {
          e.preventDefault()
          if (ready) onSave()
        }}
      >
        <div className="dialog-text">
          <h2 id={id}>{title}</h2>
          {hint && <p>{hint}</p>}
        </div>
        <div className={columns ? 'list-columns' : 'style-fields'}>{children}</div>
        <div className="dialog-actions">
          {onRemove && (
            <Button variant="danger" onClick={onRemove}>
              Remove
            </Button>
          )}
          {more}
          {cancel && <Button onClick={onClose}>Cancel</Button>}
          <Button variant="primary" type="submit" disabled={!ready}>
            {save}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
