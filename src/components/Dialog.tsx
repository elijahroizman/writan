import './share.css'
import { type ReactNode, type Ref, useId } from 'react'
import { Button, Modal } from './ui'

/** The frame of every dialog with something to fill in or choose: a title, what's asked, and what to do with it, Cancel first and the main button last. */
export function Dialog({ title, hint, children, onClose, onSave, onRemove, save, ready = true, size = '', columns, more, error, cancel = true, enter = true, ownKeys, escape = true, className = '', ref }: {
  title: string
  hint?: ReactNode
  children: ReactNode
  onClose: () => void
  onSave: () => void
  onRemove?: () => void
  save: ReactNode
  ready?: boolean
  size?: '' | 'medium' | 'wide' | 'large'
  /** Lays the fields out in two columns. */
  columns?: boolean
  /** Other buttons, at the left. */
  more?: ReactNode
  /** Why it couldn't be done. */
  error?: string | null
  /** Without it, what's changed has been already. */
  cancel?: boolean
  /** Whether Enter in a field saves. */
  enter?: boolean
  /** Keeps what's typed from the editor under it. */
  ownKeys?: boolean
  /** False for one that answers Escape itself. */
  escape?: boolean
  className?: string
  ref?: Ref<HTMLFormElement>
}) {
  const id = useId()
  return (
    <Modal placement="top" dim="light" layer="dialog" closeOnEscape={escape} onClose={onClose}>
      <form
        ref={ref}
        className={`dialog style-dialog ${size} ${className}`}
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
        {error && (
          <p className="share-error" role="alert">
            {error}
          </p>
        )}
        <div className="dialog-actions">
          {(more || onRemove) && (
            <span className="dialog-more">
              {onRemove && (
                <Button variant="danger" onClick={onRemove}>
                  Remove
                </Button>
              )}
              {more}
            </span>
          )}
          {cancel && <Button onClick={onClose}>Cancel</Button>}
          <Button variant="primary" type="submit" disabled={!ready}>
            {save}
          </Button>
        </div>
      </form>
    </Modal>
  )
}
