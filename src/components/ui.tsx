// Writan's design system: every shared piece of UI lives here, so screens look alike. Build a
// screen out of these before writing new markup and CSS; if something is missing, add it here.
// Colours, radii and type come from the tokens at the top of styles/app.css (the brand board's
// light and dark palettes), which themes override.

import { Check, ChevronDown, Copy, FileText } from 'lucide-react'
import type { ButtonHTMLAttributes, CSSProperties, HTMLAttributes, InputHTMLAttributes, TextareaHTMLAttributes, KeyboardEvent as ReactKeyboardEvent, ReactNode, Ref } from 'react'
import { createContext, Fragment, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { DocKind } from '../lib/kinds'
import { KINDS } from '../lib/kinds'
import { LOGO_PATHS, LOGO_SHADES } from '../lib/logo'
import { keyLabel } from '../lib/keys'
import { useModalFocus } from '../lib/modalFocus'
import { popUpMenu } from '../lib/systemMenu'
import { isChoice, plainColor, themeChoices, type ThemeColors } from '../lib/themeColors'

/* ───────────────────────── Brand ───────────────────────── */

/**
 * The mark: a W made of three blue sheets of paper on a dark tile. The tile stays dark in both
 * themes; a faint white ring keeps it from sinking into dark backgrounds. Readable down to 16 px.
 */
/** The app icon's three looks, from the brand board: dark tile (the default), accent blue, light tile. */
export type LogoVariant = 'dark' | 'blue' | 'light' | 'mark'

// The sheets take the theme's accent: lib/themeRuntime.ts sets --logo-* from it, and the brand's
// blue shows when it doesn't.
const shade = (key: keyof typeof LOGO_SHADES) => `var(${LOGO_SHADES[key][0]}, ${LOGO_SHADES[key][1]})`
const SHEETS = { left: shade('left'), right: shade('right'), front: shade('front'), back: shade('back') }
const LOGO_COLORS: Record<LogoVariant, { tile: string; left: string; right: string; front: string; back: string; edge?: string }> = {
  dark: { tile: '#1C1C1C', ...SHEETS },
  blue: { tile: shade('front'), left: '#FFFFFF', right: shade('paleRight'), front: shade('paleFront'), back: shade('paleBack') },
  light: { tile: '#F5F5F7', ...SHEETS, edge: '#CFCFD4' },
  mark: { tile: 'none', ...SHEETS },
}
// Styles rather than attributes, so the colors can be custom properties.
const paint = (color: string): CSSProperties => ({ fill: color, stroke: color })

/** The app icon: a W made of three sheets of paper. `mark` is the W alone, without its tile (the Home tab). */
export function Logo({ size = 24, label, className = '', variant = 'dark' }: { size?: number; label?: string; className?: string; variant?: LogoVariant }) {
  const c = LOGO_COLORS[variant]
  return (
    <svg
      className={`logo ${className}`}
      width={size}
      height={size}
      viewBox="0 0 200 200"
      role={label ? 'img' : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
    >
      {variant === 'mark' ? null : c.edge ? <rect x="1" y="1" width="198" height="198" rx="43" style={{ fill: c.tile, stroke: c.edge }} strokeWidth="2" /> : <rect width="200" height="200" rx="44" style={{ fill: c.tile }} />}
      <g transform={`translate(100 102) scale(${variant === 'mark' ? 1.5 : 1.12}) translate(-100 -102)`} strokeLinejoin="round">
        <path d={LOGO_PATHS.left} style={paint(c.left)} strokeWidth="4" />
        <path d={LOGO_PATHS.right} style={paint(c.right)} strokeWidth="4" />
        {variant !== 'mark' && <path d={LOGO_PATHS.gap} style={paint(c.tile)} strokeWidth="9" />}
        <path d={LOGO_PATHS.front} style={paint(c.front)} strokeWidth="3" />
        <path d={LOGO_PATHS.back} style={paint(c.back)} strokeWidth="3" />
      </g>
      {variant === 'dark' && <rect x="0.5" y="0.5" width="199" height="199" rx="43.5" fill="none" stroke="#FFFFFF" strokeOpacity="0.12" />}
    </svg>
  )
}

/** A file type's icon, as drawn in tabs and lists. */
export function KindIcon({ kind, size = 14 }: { kind: DocKind; size?: number }) {
  const Icon = KINDS[kind]?.icon ?? FileText
  return <Icon size={size} strokeWidth={1.75} />
}

/** A file type's icon on a soft gray tile, as on Home's cards and in pickers. File types are gray: blue means selected. */
export function DocBadge({ kind, size = 22 }: { kind: DocKind; size?: number }) {
  return (
    <span className="doc-icon" style={{ width: size, height: size }}>
      <KindIcon kind={kind} size={Math.round(size * 0.62)} />
    </span>
  )
}

/* ───────────────────────── Buttons ───────────────────────── */

type ButtonVariant = 'default' | 'primary' | 'danger' | 'primary-danger' | 'quiet'

/** A labelled button. `primary` for the one action a screen leads to; `quiet` has no fill until hovered. */
export function Button({
  variant = 'default',
  block,
  className = '',
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { variant?: ButtonVariant; block?: boolean }) {
  const variantClass = variant === 'default' ? '' : variant === 'primary-danger' ? 'primary danger' : variant
  return (
    <button type="button" className={`btn ${variantClass} ${block ? 'block' : ''} ${className}`} {...rest}>
      {children}
    </button>
  )
}

/** Copies `text`, and says so for a moment. */
export function CopyButton({ text, label = 'Copy' }: { text: string; label?: string }) {
  const [copied, setCopied] = useState(false)
  return (
    <Button
      onClick={() => {
        const done = () => {
          setCopied(true)
          window.setTimeout(() => setCopied(false), 1500)
        }
        void navigator.clipboard.writeText(text).then(done, () => {})
      }}
    >
      {copied ? <Check size={14} /> : <Copy size={14} />} {copied ? 'Copied' : label}
    </Button>
  )
}

/** A button that reads as a link inside text. */
export function LinkButton({ className = '', children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" className={`link-btn ${className}`} {...rest}>
      {children}
    </button>
  )
}

/** An icon-only button. `label` is its tooltip and accessible name. */
export function IconButton({
  label,
  active,
  size,
  children,
  className = '',
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; active?: boolean; size?: 'sm' }) {
  return (
    <button
      type="button"
      aria-label={label}
      title={label}
      aria-pressed={active}
      className={`icon-btn ${active ? 'active' : ''} ${size ?? ''} ${className}`}
      {...rest}
    >
      {children}
    </button>
  )
}

function SectionContent({ render, flush, hidden }: { render: () => ReactNode; flush: boolean; hidden: boolean }) {
  const content = render()
  if (!content) return null
  return (
    <div className={`section-body ${flush ? 'flush' : ''}`} hidden={hidden} style={hidden ? { display: 'none' } : undefined}>
      {content}
    </div>
  )
}

export function Section({
  title,
  actions,
  children,
  collapsible = false,
  defaultOpen = true,
  open: controlledOpen,
  onOpenChange,
  keepMounted = false,
  flush = false,
}: {
  title: ReactNode
  actions?: ReactNode
  /** Either static children or a render callback invoked only while the section is open (or `keepMounted`). */
  children?: ReactNode | (() => ReactNode)
  collapsible?: boolean
  defaultOpen?: boolean
  open?: boolean
  onOpenChange?: (open: boolean) => void
  /** Keeps collapsed children mounted (hidden) when DOM state must persist across collapse. */
  keepMounted?: boolean
  flush?: boolean
}) {
  const [uncontrolledOpen, setUncontrolledOpen] = useState(defaultOpen)
  const open = controlledOpen ?? uncontrolledOpen
  const toggle = () => {
    const next = !open
    if (controlledOpen === undefined) setUncontrolledOpen(next)
    onOpenChange?.(next)
  }
  const mounted = open || keepMounted
  // A soft block in a sidebar or inspector column, with a quiet gray head.
  return (
    <section className={`section ${open ? '' : 'collapsed'}`}>
      <header className="section-header">
        {collapsible ? (
          // The chevron follows the title, so collapsible titles line up with the others.
          <button type="button" className="section-title" onClick={toggle} aria-expanded={open}>
            {title}
            <ChevronDown size={13} className="section-chevron" aria-hidden />
          </button>
        ) : (
          <span className="section-title">{title}</span>
        )}
        {actions}
      </header>
      {mounted &&
        (typeof children === 'function' ? (
          <SectionContent render={children} flush={flush} hidden={!open} />
        ) : (
          children && (
            <div className={`section-body ${flush ? 'flush' : ''}`} hidden={!open} style={!open ? { display: 'none' } : undefined}>
              {children}
            </div>
          )
        ))}
    </section>
  )
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  disabled,
}: {
  value: T | null
  options: { value: T; label?: ReactNode; icon?: ReactNode; title?: string }[]
  onChange: (value: T) => void
  disabled?: boolean
}) {
  return (
    <div className="segmented" role="radiogroup">
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={value === o.value}
          title={o.title ?? (typeof o.label === 'string' ? o.label : '')}
          aria-label={o.title ?? (typeof o.label === 'string' ? o.label : o.value)}
          className={value === o.value ? 'on' : ''}
          disabled={disabled}
          onClick={() => onChange(o.value)}
        >
          {o.icon}
          {o.label}
        </button>
      ))}
    </div>
  )
}

/** Illustrated choices with native radio-button keyboard navigation. */
export function ChoiceTiles<T extends string>({ label, value, options, onChange }: {
  label: string
  value: T
  options: { value: T; label: string; icon: ReactNode }[]
  onChange: (value: T) => void
}) {
  const name = useId()
  return (
    <div className="choice-tiles" role="radiogroup" aria-label={label}>
      {options.map((option) => (
        <label className="choice-tile" key={option.value}>
          <input type="radio" name={name} value={option.value} checked={value === option.value} onChange={() => onChange(option.value)} />
          <span className="choice-tile-content">
            {option.icon}
            <span>{option.label}</span>
          </span>
        </label>
      ))}
    </div>
  )
}

/** Numeric input that commits on Enter/blur, with arrow-key nudging (⇧ for ×10). */
export function NumberField({
  label,
  value,
  onCommit,
  onEnter,
  suffix,
  step = 1,
  precision = 0,
  disabled,
  min,
  max,
  takesOnLeave,
}: {
  label: ReactNode
  value: number | null
  onCommit: (value: number) => void
  /** After Enter takes the value, to hand the keyboard back to the document. */
  onEnter?: () => void
  suffix?: string
  step?: number
  precision?: number
  disabled?: boolean
  min?: number
  max?: number
  /** Takes what the arrow keys come to when the field is left, as it takes what's typed, not at each step. */
  takesOnLeave?: boolean
}) {
  const format = (v: number | null) => (v == null || Number.isNaN(v) ? '' : String(Number(v.toFixed(precision))))
  const formatted = format(value)
  const [draft, setDraft] = useState<string | null>(null)
  const dirty = useRef(false)
  const cancelled = useRef(false)

  const clamp = (v: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, v))
  const commit = (raw: string) => {
    const cleaned = raw.replace(/[^0-9.+-]/g, '')
    const parsed = Number(cleaned)
    if (raw.trim() === '' || cleaned === '' || Number.isNaN(parsed)) return
    const next = clamp(parsed)
    if (next !== value) onCommit(next)
  }

  return (
    <label className="field">
      <span className="field-label">{label}</span>
      <input
        value={draft ?? formatted}
        disabled={disabled}
        inputMode="decimal"
        onFocus={(e) => {
          dirty.current = false
          cancelled.current = false
          setDraft(formatted)
          e.currentTarget.select()
        }}
        onBlur={(e) => {
          if (!cancelled.current && dirty.current) commit(e.currentTarget.value)
          dirty.current = false
          cancelled.current = false
          setDraft(null)
        }}
        onChange={(e) => {
          dirty.current = true
          setDraft(e.currentTarget.value)
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            if (dirty.current) commit(e.currentTarget.value)
            dirty.current = false
            cancelled.current = true
            setDraft(null)
            e.currentTarget.blur()
            onEnter?.()
          } else if (e.key === 'Escape') {
            dirty.current = false
            cancelled.current = true
            setDraft(null)
            e.currentTarget.blur()
          } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
            e.preventDefault()
            const delta = (e.key === 'ArrowUp' ? step : -step) * (e.shiftKey ? 10 : 1)
            const from = takesOnLeave && dirty.current ? Number(e.currentTarget.value) || 0 : (value ?? 0)
            const next = clamp(from + delta)
            dirty.current = !!takesOnLeave
            setDraft(format(next))
            if (!takesOnLeave) onCommit(next)
          }
        }}
      />
      {suffix && <span className="field-suffix">{suffix}</span>}
    </label>
  )
}

export function SelectField({
  label,
  value,
  options,
  onChange,
  onPicked,
  disabled,
  placeholder,
  testId,
}: {
  label?: ReactNode
  value: string | null
  options: { value: string; label: string }[]
  onChange: (value: string) => void
  /** After a choice is made, to hand the keyboard back to the document. Not called while arrow keys step through a closed list. */
  onPicked?: () => void
  disabled?: boolean
  placeholder?: string
  testId?: string
}) {
  const known = value != null && options.some((o) => o.value === value)
  const select = useRef<HTMLSelectElement>(null)
  const stepping = useRef(false)
  return (
    <label
      className="field"
      onMouseDown={(e) => {
        stepping.current = false
        // A click on the label beside the list should open it, not just focus it.
        const el = select.current
        if (!el || disabled || e.target === el) return
        e.preventDefault()
        el.focus()
        try {
          el.showPicker()
        } catch {
          // Older WebKit has no showPicker for selects; the list stays focused for the keyboard.
        }
      }}
    >
      {label && <span className="field-label">{label}</span>}
      <select
        ref={select}
        data-testid={testId}
        value={known ? value! : ''}
        disabled={disabled}
        onKeyDown={(e) => {
          stepping.current = /^(Arrow|Page|Home|End)/.test(e.key)
        }}
        onChange={(e) => {
          onChange(e.currentTarget.value)
          if (!stepping.current) onPicked?.()
        }}
      >
        {!known && <option value="">{value ?? placeholder ?? '—'}</option>}
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      <ChevronDown size={14} className="chevron" />
    </label>
  )
}

/** A color. With a document's `theme` it offers those colors too, and one picked there comes with its name: `8FAADC@accent1+40`. */
export function ColorField({
  value,
  onChange,
  label,
  disabled,
  theme,
}: {
  value: string | null
  onChange: (hex: string) => void
  label?: string
  disabled?: boolean
  theme?: ThemeColors
}) {
  const hex = normalizeHex(value)
  // Shown with its #, as hex colors are written everywhere else.
  const shown = hex ? `#${hex}` : ''
  const [text, setText] = useState(shown)
  useEffect(() => setText(shown), [shown])
  return (
    <label className="field">
      <span className="color-input" style={{ background: hex ? `#${hex}` : 'transparent' }}>
        <input
          type="color"
          disabled={disabled}
          value={`#${hex ?? '000000'}`}
          onChange={(e) => onChange(e.currentTarget.value.slice(1).toUpperCase())}
        />
      </span>
      <input
        value={text}
        disabled={disabled}
        placeholder={label ?? 'Mixed'}
        spellCheck={false}
        onChange={(e) => setText(e.currentTarget.value)}
        onBlur={(e) => {
          const next = normalizeHex(e.currentTarget.value)
          if (next && next !== hex) onChange(next)
          else setText(shown)
        }}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur()
        }}
      />
      {theme && <ThemeColorsButton theme={theme} value={value} disabled={disabled} onPick={onChange} />}
    </label>
  )
}

/** The colors of a document's theme and their shades, from a small button beside a color. It gives `onPick` the same as a `ColorField` with a `theme`. */
export function ThemeColorsButton({ theme, value, onPick, disabled }: { theme: ThemeColors; value: string | null | undefined; onPick: (color: string) => void; disabled?: boolean }) {
  const [menu, setMenu] = useState<{ x: number; y: number; align: 'end'; opener: HTMLElement | null } | null>(null)
  return (
    <>
      <button
        type="button"
        className="theme-colors"
        title="Theme colors"
        aria-label="Theme colors"
        aria-haspopup="menu"
        aria-expanded={!!menu}
        disabled={disabled}
        onMouseDown={(e) => e.preventDefault()}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect()
          // From the keyboard, it takes the focus.
          setMenu({ x: r.right, y: r.bottom + 4, align: 'end', opener: e.detail ? null : e.currentTarget })
        }}
      >
        <ChevronDown size={14} />
      </button>
      {menu && (
        <PopoverMenu
          anchor={menu}
          opener={menu.opener}
          columns={theme.length}
          onClose={() => setMenu(null)}
          items={themeChoices(theme).map((choice) => ({
            label: choice.label,
            icon: <span className={`swatch ${isChoice(value, choice) ? 'on' : ''}`} style={{ background: plainColor(choice.color) }} />,
            onSelect: () => onPick(choice.color.slice(1)),
          }))}
        />
      )}
    </>
  )
}

/** `RRGGBB` for a color, or null for what isn't one. How clear it is and a theme's name for it are left out. */
export function normalizeHex(value: string | null | undefined): string | null {
  if (!value) return null
  let v = plainColor(value).trim().replace(/^#/, '')
  if (/^[0-9a-f]{3}$/i.test(v)) v = v.replace(/./g, (c) => c + c)
  return /^[0-9a-f]{6}([0-9a-f]{2})?$/i.test(v) ? v.slice(0, 6).toUpperCase() : null
}

export interface MenuEntry {
  label: string
  /** What a menu with columns shows. Menus of names have none, as the system's don't. */
  icon?: ReactNode
  /** Its keys, such as Mod+C. */
  shortcut?: string
  onSelect: () => void
  separatorBefore?: boolean
  danger?: boolean
  disabled?: boolean
  /** For one that's on or off. */
  checked?: boolean
  /** Starts a group under this title. */
  heading?: string
  /** Optional warm-up triggered on pointerdown or after a brief hover/focus dwell. */
  onIntent?: () => void
}

/** A menu's items in groups, with a line between them. Empty groups are left out. */
export const inGroups = (groups: readonly (readonly MenuEntry[])[]): MenuEntry[] =>
  groups.filter((g) => g.length).flatMap((g, at) => g.map((item, i) => ({ ...item, separatorBefore: i ? item.separatorBefore : at > 0 })))

/** The item under or over the one at `at`, in a menu with columns. */
function nextRow(items: HTMLElement[], at: number, down: boolean) {
  const from = items[at].getBoundingClientRect()
  const order = items.map((_, i) => i)
  if (!down) order.reverse()
  const row = order.map((i) => ({ i, r: items[i].getBoundingClientRect() })).filter(({ r }) => (down ? r.top > from.top + 1 : r.top < from.top - 1))
  return row.filter(({ r }) => Math.abs(r.top - row[0].r.top) < 1).sort((a, b) => Math.abs(a.r.left - from.left) - Math.abs(b.r.left - from.left))[0]?.i ?? at
}

/** Whether something is in a `Modal`, so that its menus go over that one. */
const InModal = createContext(false)

/** The width of an `IconButton`. */
const ICON_BUTTON = 28

interface PopoverMenuProps {
  anchor: { x: number; y: number; align?: 'start' | 'end' }
  items: MenuEntry[]
  onClose: () => void
  opener?: HTMLElement | null
  columns?: number
  named?: boolean
  stays?: boolean
}

/**
 * A menu anchored to a point or element. With `align: 'end'` its right edge sits at `x`. In the app
 * it's the system's own (lib/systemMenu.ts). Writan draws it in a browser, and where the system's
 * can't do it: `columns` makes the items a grid of their icons, named when pointed at or (`named`) under them, and one that
 * `stays` is open until it's left, to turn several things on or off.
 *
 * Pass `opener`, the control that opened it, and the menu takes focus: the first item is focused,
 * Tab closes it, and closing hands focus back to `opener`. Without it focus stays where it was, as
 * the editors' context menus need. Arrow keys, Home and End move between items whenever focus is in the menu.
 */
export function PopoverMenu(props: PopoverMenuProps) {
  const system = !props.columns && !props.stays
  const [drawn, setDrawn] = useState(!system)
  const { x, y } = props.anchor
  const latest = useRef(props)
  latest.current = props
  useEffect(() => {
    if (!system) return
    let here = true
    // The system's open from their left edge, so one at a button's right end starts at its left.
    const left = latest.current.anchor.align === 'end' ? Math.max(0, x - ICON_BUTTON) : x
    // Not at once: in development, React runs this twice.
    const opening = window.setTimeout(async () => {
      const shown = await popUpMenu(latest.current.items, { x: left, y }, (item) => {
        if (!here) return
        here = false
        latest.current.onClose()
        item.onSelect()
      })
      if (!here) return
      if (shown) latest.current.onClose()
      else setDrawn(true)
    })
    return () => {
      here = false
      window.clearTimeout(opening)
    }
  }, [x, y, system])
  return drawn ? <DrawnMenu {...props} /> : null
}

function DrawnMenu({ anchor, items, onClose, opener, columns, named, stays }: PopoverMenuProps) {
  const ref = useRef<HTMLDivElement>(null)
  const intentTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const [pos, setPos] = useState(anchor)
  const managesFocus = opener != null
  const over = useContext(InModal) ? 'in-modal' : ''

  const clearIntent = () => {
    if (intentTimer.current !== undefined) {
      clearTimeout(intentTimer.current)
      intentTimer.current = undefined
    }
  }
  const scheduleIntent = (fn?: () => void) => {
    clearIntent()
    if (!fn) return
    intentTimer.current = setTimeout(() => {
      intentTimer.current = undefined
      fn()
    }, 75)
  }
  useEffect(() => clearIntent, [])

  useEffect(() => {
    if (!opener) return
    const menu = ref.current
    menu?.querySelector<HTMLButtonElement>('.menu-item:not(:disabled)')?.focus()
    return () => {
      // Only take focus back if it's still in the menu (or lost with it), not if an item moved it on.
      const now = document.activeElement
      if (opener.isConnected && (!now || now === document.body || menu?.contains(now))) opener.focus()
    }
  }, [opener])

  const onMenuKey = (e: ReactKeyboardEvent) => {
    const enabled = [...(ref.current?.querySelectorAll<HTMLButtonElement>('.menu-item:not(:disabled)') ?? [])]
    if (!enabled.length) return
    const at = enabled.indexOf(document.activeElement as HTMLButtonElement)
    const aside = columns && { ArrowRight: 1, ArrowLeft: -1 }[e.key]
    const to =
      aside ? (at + aside + enabled.length) % enabled.length
      : columns && /^Arrow(Up|Down)$/.test(e.key) ? nextRow(enabled, Math.max(0, at), e.key === 'ArrowDown')
      : e.key === 'ArrowDown' ? (at + 1) % enabled.length
      : e.key === 'ArrowUp' ? (at <= 0 ? enabled.length - 1 : at - 1)
      : e.key === 'Home' ? 0
      : e.key === 'End' ? enabled.length - 1
      : null
    if (to != null) {
      e.preventDefault()
      enabled[to].focus()
    } else if (e.key === 'Tab' && managesFocus) {
      e.preventDefault()
      onClose()
    }
  }

  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const { innerWidth, innerHeight } = window
    const rect = el.getBoundingClientRect()
    setPos({
      x: Math.max(8, Math.min(anchor.align === 'end' ? anchor.x - rect.width : anchor.x, innerWidth - rect.width - 8)),
      y: anchor.y + rect.height > innerHeight - 8 ? Math.max(8, anchor.y - rect.height) : anchor.y,
    })
  }, [anchor])

  useEffect(() => {
    // First, and only for the menu: an editor has its own use for Escape.
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape') return
      e.preventDefault()
      e.stopPropagation()
      onClose()
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [onClose])

  return createPortal(
    <>
      <div className={`menu-backdrop ${over}`} onMouseDown={onClose} onContextMenu={(e) => (e.preventDefault(), onClose())} />
      <div
        className={`menu ${columns ? 'grid' : ''} ${named ? 'named' : ''} ${over}`}
        ref={ref}
        style={{ left: pos.x, top: pos.y, gridTemplateColumns: columns && `repeat(${columns}, 1fr)` }}
        role="menu"
        onKeyDown={onMenuKey}
        // A context menu leaves focus where it was: a click on an item doesn't take it from the field.
        onMouseDown={managesFocus ? undefined : (e) => e.preventDefault()}
      >
        {items.map((item, i) => (
          <Fragment key={i}>
            {item.separatorBefore && <div className="menu-sep" />}
            {item.heading && <div className="menu-heading">{item.heading}</div>}
            <button
              type="button"
              role={item.checked === undefined ? 'menuitem' : 'menuitemcheckbox'}
              aria-checked={item.checked}
              title={columns ? item.label : undefined}
              aria-label={columns ? item.label : undefined}
              className={`menu-item ${item.danger ? 'danger' : ''}`}
              disabled={item.disabled}
              onPointerEnter={item.onIntent ? () => scheduleIntent(item.onIntent) : undefined}
              onPointerLeave={item.onIntent ? clearIntent : undefined}
              onFocus={item.onIntent ? () => scheduleIntent(item.onIntent) : undefined}
              onBlur={item.onIntent ? clearIntent : undefined}
              onPointerDown={
                item.onIntent
                  ? () => {
                      clearIntent()
                      item.onIntent?.()
                    }
                  : undefined
              }
              onClick={() => {
                clearIntent()
                if (!stays || item.checked === undefined) onClose()
                item.onSelect()
              }}
            >
              {item.checked !== undefined && <Check size={14} aria-hidden style={{ visibility: item.checked ? undefined : 'hidden' }} />}
              {columns && item.icon}
              {(!columns || named) && <span className="label">{item.label}</span>}
              <Kbd keys={item.shortcut} />
            </button>
          </Fragment>
        ))}
      </div>
    </>,
    document.body,
  )
}

/**
 * Insert-table size picker. The grid grows as the pointer nears its edge, up to `max`,
 * so a big table is one sweep away without a huge empty grid up front.
 */
export function TableSizePicker({ onPick, max = { rows: 20, cols: 10 } }: { onPick: (rows: number, cols: number) => void; max?: { rows: number; cols: number } }) {
  const [hover, setHover] = useState({ rows: 0, cols: 0 })
  const rows = Math.min(max.rows, Math.max(6, hover.rows + 1))
  const cols = Math.min(max.cols, Math.max(6, hover.cols + 1))
  return (
    <div className="table-picker" onMouseLeave={() => setHover({ rows: 0, cols: 0 })}>
      <div className="table-picker-grid" style={{ gridTemplateColumns: `repeat(${cols}, 18px)` }}>
        {Array.from({ length: rows * cols }, (_, i) => {
          const r = Math.floor(i / cols) + 1
          const c = (i % cols) + 1
          return (
            <button
              key={`${r}-${c}`}
              type="button"
              aria-label={`${r} by ${c}`}
              className={r <= hover.rows && c <= hover.cols ? 'on' : ''}
              onMouseEnter={() => setHover({ rows: r, cols: c })}
              onFocus={() => setHover({ rows: r, cols: c })}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => onPick(r, c)}
            />
          )
        })}
      </div>
      <span className="table-picker-caption">
        {hover.rows ? `${hover.rows} ${hover.rows === 1 ? 'row' : 'rows'} × ${hover.cols} ${hover.cols === 1 ? 'column' : 'columns'}` : 'Choose a size'}
      </span>
    </div>
  )
}

/** An on/off switch, for settings. */
export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={`switch ${checked ? 'on' : ''}`}
      disabled={disabled}
      onClick={() => onChange(!checked)}
    >
      <span className="switch-knob" />
    </button>
  )
}

/* ───────────────────────── Text ───────────────────────── */

/** A shortcut, a Hotkeys string (Mod+Shift+K) shown in this platform's keys. Renders nothing for an empty one. */
export function Kbd({ keys, className = '' }: { keys: string | null | undefined; className?: string }) {
  if (!keys) return null
  return <kbd className={`kbd ${className}`}>{keyLabel(keys)}</kbd>
}

/** Secondary text under a label: “muted” for something to read, “faint” for something to skim. */
export function Hint({ tone = 'muted', as: Tag = 'span', className = '', children }: { tone?: 'muted' | 'faint'; as?: 'span' | 'p'; className?: string; children: ReactNode }) {
  return <Tag className={`hint ${tone} ${className}`}>{children}</Tag>
}

/** A dashed box saying there's nothing here yet. */
export function EmptyState({ children }: { children: ReactNode }) {
  return <div className="empty-state">{children}</div>
}

/* ───────────────────────── Surfaces ───────────────────────── */

/**
 * A dimmed layer over the app holding one panel (`children`): Settings, the setup screen, message
 * boxes, pickers. Clicking the dim area calls `onClose`; Esc does too when `closeOnEscape` is set
 * (leave it off if the panel handles its own keys). Tab stays in the front one, and closing it gives
 * the focus back to what opened it (lib/modalFocus.ts). `placement: 'top'` sits a picker high up, like
 * the command palette; `dim: 'blur'` hides the app almost completely, for the welcome screen.
 * `layer` orders stacked modals: sheet (Settings) < picker < dialog (message boxes).
 */
export function Modal({
  onClose,
  closeOnEscape = false,
  placement = 'center',
  dim = 'normal',
  layer = 'sheet',
  className = '',
  children,
}: {
  onClose?: () => void
  closeOnEscape?: boolean
  placement?: 'center' | 'top'
  dim?: 'normal' | 'light' | 'blur'
  layer?: 'sheet' | 'picker' | 'welcome' | 'dialog'
  className?: string
  children: ReactNode
}) {
  const backdrop = useRef<HTMLDivElement>(null)
  useModalFocus(backdrop)
  const close = useRef(onClose)
  close.current = onClose
  useEffect(() => {
    if (!closeOnEscape) return
    const onKey = (e: KeyboardEvent) => {
      // A menu of its own that's open closes first.
      if (e.key !== 'Escape' || !close.current || document.querySelector('.menu.in-modal')) return
      e.preventDefault()
      close.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [closeOnEscape])
  return (
    <div
      ref={backdrop}
      className={`modal-backdrop modal-${placement} modal-dim-${dim} modal-layer-${layer} ${className}`}
      onMouseDown={(e) => {
        if (e.target !== e.currentTarget) return
        // Or the click would take the focus from what closing gives it back to.
        e.preventDefault()
        onClose?.()
      }}
    >
      <InModal value={true}>{children}</InModal>
    </div>
  )
}

/* ───────────────────────── Settings & forms ───────────────────────── */

/** One setting: its name and a hint on the left, the control on the right (or below with `column`). `bare` leaves children unwrapped, for several blocks under the label. */
export function SettingsRow({
  label,
  hint,
  children,
  column,
  bare,
  className = '',
}: {
  label: ReactNode
  hint?: ReactNode
  children?: ReactNode
  column?: boolean
  bare?: boolean
  className?: string
}) {
  return (
    <div className={`settings-row ${column ? 'column' : ''} ${className}`}>
      <div className="settings-row-text">
        <span className="settings-label">{label}</span>
        {hint && <span className="settings-hint">{hint}</span>}
      </div>
      {children && (bare ? children : <div className="settings-row-control">{children}</div>)}
    </div>
  )
}

/**
 * A titled group of settings: a quiet title (with `actions` at its end and an optional one-line
 * `hint`), then a card holding the rows.
 */
export function SettingsSection({
  title,
  hint,
  actions,
  className = '',
  children,
  ...rest
}: Omit<HTMLAttributes<HTMLElement>, 'title'> & { title: ReactNode; hint?: ReactNode; actions?: ReactNode; 'data-testid'?: string }) {
  return (
    <section className={`settings-section ${className}`} {...rest}>
      <div className="settings-section-head">
        <h3>{title}</h3>
        {actions && <span className="settings-section-actions">{actions}</span>}
      </div>
      {hint && <p className="settings-section-hint">{hint}</p>}
      <div className="settings-card">{children}</div>
    </section>
  )
}

/** A checkbox with its label. */
export function Checkbox({
  checked,
  onChange,
  label,
  disabled,
  className = '',
}: {
  checked: boolean
  onChange: (checked: boolean) => void
  label: ReactNode
  disabled?: boolean
  className?: string
}) {
  return (
    <label className={`check ${className}`}>
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.currentTarget.checked)} />
      {label}
    </label>
  )
}

/** A text input in the field style, with an optional leading icon (a search box, a name) and what comes after the text. */
export function TextField({ icon, label, suffix, className = '', ...rest }: InputHTMLAttributes<HTMLInputElement> & { icon?: ReactNode; label?: ReactNode; suffix?: string }) {
  return (
    <label className={`field ${className}`}>
      {icon}
      {label && <span className="field-label">{label}</span>}
      <input spellCheck={false} {...rest} />
      {suffix && <span className="field-suffix">{suffix}</span>}
    </label>
  )
}

/** A box for a few lines of text, in the field style. */
export function TextArea({ className = '', ...rest }: TextareaHTMLAttributes<HTMLTextAreaElement> & { ref?: Ref<HTMLTextAreaElement> }) {
  return <textarea className={`text-area ${className}`} rows={2} {...rest} />
}

/**
 * A row of pill tabs that filter what's below (Home's Recent filter). Each option can carry a
 * colour dot, e.g. its file type's colour. `away` dims one that can't be used now, and says why.
 */
export function PillTabs<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T
  options: { value: T; label: ReactNode; color?: string; away?: string }[]
  onChange: (value: T) => void
  label: string
}) {
  return (
    <div className="pill-tabs" role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" role="tab" aria-selected={value === o.value} className={`${value === o.value ? 'on' : ''} ${o.away ? 'away' : ''}`} title={o.away} aria-description={o.away} onClick={() => onChange(o.value)}>
          {o.color && <span className="pill-dot" style={{ background: o.color }} />}
          {o.label}
        </button>
      ))}
    </div>
  )
}

/** Steps as dots: where you are in a short sequence (the welcome tour). */
export function StepDots({ count, current, onPick, label = 'Steps' }: { count: number; current: number; onPick?: (index: number) => void; label?: string }) {
  const id = useId()
  return (
    <div className="step-dots" role="tablist" aria-label={label}>
      {Array.from({ length: count }, (_, i) => (
        <button
          key={`${id}-${i}`}
          type="button"
          role="tab"
          aria-selected={i === current}
          aria-label={`Step ${i + 1} of ${count}`}
          className={i === current ? 'on' : i < current ? 'past' : ''}
          disabled={!onPick}
          onClick={() => onPick?.(i)}
        />
      ))}
    </div>
  )
}

export function Spinner({ size = 18 }: { size?: number }) {
  return (
    <svg className="spin" width={size} height={size} viewBox="0 0 24 24" fill="none" aria-hidden>
      <circle cx="12" cy="12" r="9" stroke="currentColor" strokeOpacity="0.2" strokeWidth="2.5" />
      <path d="M21 12a9 9 0 0 0-9-9" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" />
    </svg>
  )
}

export function CenterState({ title, children, spinner }: { title?: string; children?: ReactNode; spinner?: boolean }) {
  return (
    <div className="center-state">
      <div className="box">
        {spinner && <Spinner size={22} />}
        {title && <h3>{title}</h3>}
        {children}
      </div>
    </div>
  )
}
