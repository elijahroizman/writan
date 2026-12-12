import { createContext, type ReactNode } from 'react'
import { Check, ChevronLeft, ChevronRight, X } from 'lucide-react'

export function Heading({
  title,
  close,
  back,
  apply,
  action,
}: {
  title: string
  close?: () => void
  back?: boolean
  apply?: boolean
  action?: ReactNode
}) {
  return (
    <header className="m-top">
      {close ? (
        <button data-dismiss className="m-circle" aria-label={back ? 'Back' : 'Close'} onClick={close}>
          {back ? <ChevronLeft /> : <X size={22} />}
        </button>
      ) : (
        <span />
      )}
      <strong>{title}</strong>
      {action ??
        (apply ? (
          <button className="m-circle m-blue" aria-label="Apply" onClick={close}>
            <Check />
          </button>
        ) : (
          <span />
        ))}
    </header>
  )
}
export function Row({
  icon,
  children,
  detail,
  onClick,
  arrow = true,
}: {
  icon?: ReactNode
  children: ReactNode
  detail?: ReactNode
  onClick: () => void
  arrow?: boolean
}) {
  return (
    <button type="button" className="m-row" onClick={onClick}>
      {icon}
      <span>
        {children}
        {detail && <small>{detail}</small>}
      </span>
      {arrow && <ChevronRight size={17} />}
    </button>
  )
}
export function Toggle({ children, checked, change }: { children: ReactNode; checked: boolean; change: (on: boolean) => void }) {
  return (
    <label className="m-row">
      {children}
      <input type="checkbox" role="switch" checked={checked} onChange={(e) => change(e.target.checked)} />
    </label>
  )
}

export function Segments<T extends string>({ options, value, change }: { options: readonly T[]; value: T; change: (v: T) => void }) {
  return (
    <div className="m-segment">
      {options.map((name) => (
        <button key={name} aria-pressed={value === name} onClick={() => change(name)}>
          {name}
        </button>
      ))}
    </div>
  )
}

export const Capture = createContext<(insert: (file: File) => Promise<void>) => void>(() => {})
