import '../../components/share.css'
import { type ReactNode, useId } from 'react'
import { Button, Modal } from '../../components/ui'

const SIZES = { wide: 'reference-dialog', columns: 'list-dialog' }

/** The frame of the Word editor's dialogs: a title, the fields, and what to do with them. `columns` lays them out side by side. */
export function Dialog({ title, hint, children, onClose, onSave, onRemove, save, ready = true, size }: {
  title: string
  hint?: string
  children: ReactNode
  onClose: () => void
  onSave: () => void
  onRemove?: () => void
  save: string
  ready?: boolean
  size?: keyof typeof SIZES
}) {
  const id = useId()
  return (
    <Modal dim="light" layer="dialog" closeOnEscape onClose={onClose}>
      <form
        className={`dialog style-dialog ${size ? SIZES[size] : ''}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={id}
        onSubmit={(e) => {
          e.preventDefault()
          if (ready) onSave()
        }}
      >
        <div className="dialog-text">
          <h2 id={id}>{title}</h2>
          {hint && <p>{hint}</p>}
        </div>
        <div className={size === 'columns' ? 'list-columns' : 'style-fields'}>{children}</div>
        <div className="dialog-actions">
          {onRemove && (
            <Button variant="danger" onClick={onRemove}>
              Remove
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={!ready}>
            {save}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
