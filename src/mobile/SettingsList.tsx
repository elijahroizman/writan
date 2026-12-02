// The pieces phone Settings is made of, drawn the way iOS draws its own: inset grouped lists of
// rows, each with a label on the left and its value or control on the right. See MobileSettings.tsx.
import { Check, ChevronRight } from 'lucide-react'
import type { ReactNode } from 'react'
import { createContext, useContext } from 'react'

/** Every page Settings can push. */
export type PageId = 'root' | 'appearance' | 'theme-light' | 'theme-dark' | 'add-theme' | 'documents' | 'ocr' | 'privacy' | 'about' | 'licenses'

export const PAGE_TITLES: Record<PageId, string> = {
  root: 'Settings',
  appearance: 'Appearance',
  'theme-light': 'Light appearance',
  'theme-dark': 'Dark appearance',
  'add-theme': 'Add a theme',
  documents: 'Documents',
  ocr: 'Text in scanned PDFs',
  privacy: 'Privacy',
  about: 'About',
  licenses: 'Licenses',
}

export const NavContext = createContext<{ push: (page: PageId) => void; pop: () => void }>({ push: () => {}, pop: () => {} })
/** Pushes a page over the one showing, or goes back. */
export const useNav = () => useContext(NavContext)

/** A rounded group of rows, with an optional heading over it and a note under it. */
export function Group({ header, footer, children, label, busy }: { header?: ReactNode; footer?: ReactNode; children: ReactNode; label?: string; busy?: boolean }) {
  return (
    <section className="ms-group" aria-label={label ?? (typeof header === 'string' ? header : undefined)}>
      {header && <h3 className="ms-group-head">{header}</h3>}
      <div className="ms-list" data-busy={busy || undefined}>
        {children}
      </div>
      {footer && <div className="ms-group-foot">{footer}</div>}
    </section>
  )
}

/** A white symbol on a colored square, like the icons in iOS Settings. */
export function Tile({ color, children }: { color: string; children: ReactNode }) {
  return (
    <span className="ms-tile" style={{ background: color }} aria-hidden="true">
      {children}
    </span>
  )
}

/** A row that pushes a page: its label, its current value and a chevron. */
export function NavRow({ icon, label, sub, value, onClick }: { icon?: ReactNode; label: ReactNode; sub?: ReactNode; value?: ReactNode; onClick: () => void }) {
  return (
    <button type="button" className="ms-row ms-tap" data-icon={icon ? '' : undefined} onClick={onClick}>
      {icon}
      {sub ? (
        <span className="ms-row-text">
          <span className="ms-row-label">{label}</span>
          <span className="ms-row-sub">{sub}</span>
        </span>
      ) : (
        <span className="ms-row-label">{label}</span>
      )}
      {value !== undefined && <span className="ms-row-value">{value}</span>}
      <ChevronRight size={18} strokeWidth={2.5} className="ms-chevron" aria-hidden="true" />
    </button>
  )
}

/** One choice of several: a checkmark on the right shows the one chosen. */
export function CheckRow({ label, sub, lead, checked, onClick, disabled }: { label: ReactNode; sub?: ReactNode; lead?: ReactNode; checked: boolean; onClick: () => void; disabled?: boolean }) {
  return (
    <button type="button" role="radio" aria-checked={checked} className="ms-row ms-tap" data-icon={lead ? '' : undefined} disabled={disabled} onClick={onClick}>
      {lead}
      <span className="ms-row-text">
        <span className="ms-row-label">{label}</span>
        {sub && <span className="ms-row-sub">{sub}</span>}
      </span>
      <span className="ms-checkmark" aria-hidden="true">
        {checked && <Check size={20} strokeWidth={2.75} />}
      </span>
    </button>
  )
}

/** A setting that's on or off. The whole row flips it, as on iOS. */
export function SwitchRow({ icon, label, checked, onChange }: { icon?: ReactNode; label: string; checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <label className="ms-row" data-icon={icon ? '' : undefined}>
      {icon}
      <span className="ms-row-label">{label}</span>
      <input type="checkbox" role="switch" className="ms-switch" checked={checked} onChange={(e) => onChange(e.currentTarget.checked)} />
    </label>
  )
}

/** A label and a value that can't be changed here. */
export function ValueRow({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="ms-row">
      <span className="ms-row-label">{label}</span>
      <span className="ms-row-value">{value}</span>
    </div>
  )
}

/** A row that does something rather than going somewhere: in the accent, like iOS's buttons in lists. */
export function ActionRow({ icon, label, trailing, onClick, disabled }: { icon?: ReactNode; label: ReactNode; trailing?: ReactNode; onClick: () => void; disabled?: boolean }) {
  return (
    <button type="button" className="ms-row ms-tap ms-action" data-icon={icon ? '' : undefined} disabled={disabled} onClick={onClick}>
      {icon}
      <span className="ms-row-label">{label}</span>
      {trailing}
    </button>
  )
}
