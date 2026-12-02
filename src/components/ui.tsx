// Writan's design system: every shared piece of UI lives here, so screens look alike. Build a
// screen out of these before writing new markup and CSS; if something is missing, add it here.
// Colours, radii and type come from the tokens at the top of styles/app.css (the brand board's
// light and dark palettes), which themes override.

import { AlignCenter, AlignJustify, AlignLeft, AlignRight, ChevronDown, ChevronRight, ChevronsUpDown, FileText, Minus, Plus } from 'lucide-react'
import type { ButtonHTMLAttributes, CSSProperties, InputHTMLAttributes, KeyboardEvent as ReactKeyboardEvent, MouseEvent as ReactMouseEvent, ReactNode } from 'react'
import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { DocKind } from '../lib/kinds'
import { KINDS } from '../lib/kinds'
import { isMobile, shortcut } from '../lib/platform'

/* ───────────────────────── Brand ───────────────────────── */

/**
 * The mark: a W made of three blue sheets of paper on a dark tile. The tile stays dark in both
 * themes; a faint white ring keeps it from sinking into dark backgrounds. Readable down to 16 px.
 */
/** The app icon's three looks, from the brand board: dark tile (the default), accent blue, light tile. */
export type LogoVariant = 'dark' | 'blue' | 'light'

const LOGO_COLORS: Record<LogoVariant, { tile: string; left: string; right: string; front: string; back: string; edge?: string }> = {
  dark: { tile: '#1C1C1C', left: '#7FAAFF', right: '#2F66D8', front: '#4F8CFF', back: '#3B74EA' },
  blue: { tile: '#4F8CFF', left: '#FFFFFF', right: '#D5E3FF', front: '#F3F7FF', back: '#BFD3FF' },
  light: { tile: '#F5F5F7', left: '#7FAAFF', right: '#2F66D8', front: '#4F8CFF', back: '#3B74EA', edge: '#CFCFD4' },
}

/** The app icon: a W made of three sheets of paper. */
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
      {c.edge ? <rect x="1" y="1" width="198" height="198" rx="43" fill={c.tile} stroke={c.edge} strokeWidth="2" /> : <rect width="200" height="200" rx="44" fill={c.tile} />}
      <g transform="translate(100 102) scale(1.12) translate(-100 -102)" strokeLinejoin="round">
        <path d="M45 56 H67 L93 148 H71 Z" fill={c.left} stroke={c.left} strokeWidth="4" />
        <path d="M133 56 H155 L129 148 H107 Z" fill={c.right} stroke={c.right} strokeWidth="4" />
        <path d="M71 148 L89 88 H111 L129 148 H107 L100 124.7 L93 148 Z" fill={c.tile} stroke={c.tile} strokeWidth="9" />
        <path d="M71 148 L89 88 H100 V124.7 L93 148 Z" fill={c.front} stroke={c.front} strokeWidth="3" />
        <path d="M100 88 H111 L129 148 H107 L100 124.7 Z" fill={c.back} stroke={c.back} strokeWidth="3" />
      </g>
      {variant === 'dark' && <rect x="0.5" y="0.5" width="199" height="199" rx="43.5" fill="none" stroke="#FFFFFF" strokeOpacity="0.12" />}
    </svg>
  )
}

/** The logo beside the name, as on Home and the welcome screen. `size` is the logo's. */
export function Wordmark({ size = 32, variant }: { size?: number; variant?: LogoVariant }) {
  return (
    <span className="wordmark" style={{ '--wordmark-size': `${size}px` } as CSSProperties}>
      <Logo size={size} variant={variant} />
      <span className="wordmark-name">Writan</span>
    </span>
  )
}

/** A file type's icon, as drawn in tabs and lists. */
export function KindIcon({ kind, size = 14 }: { kind: DocKind; size?: number }) {
  const Icon = KINDS[kind]?.icon ?? FileText
  return <Icon size={size} strokeWidth={1.75} />
}

/** A file type's icon on its colour, as on Home's cards and in pickers. */
export function DocBadge({ kind, size = 22 }: { kind: DocKind; size?: number }) {
  return (
    <span className="doc-icon" style={{ background: KINDS[kind]?.color ?? 'var(--kind-txt)', width: size, height: size }}>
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

/** A button that reads as a link inside text. */
export function LinkButton({ className = '', children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button type="button" className={`link-btn ${className}`} {...rest}>
      {children}
    </button>
  )
}

/** A tall button in an insert or annotate grid: an icon with a short label under it. `active` marks the selected tool. */
export function ToolButton({
  icon,
  label,
  active,
  className = '',
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { icon: ReactNode; label: ReactNode; active?: boolean }) {
  return (
    <button type="button" className={`tool-btn ${active ? 'on' : ''} ${className}`} {...rest}>
      {icon}
      <span>{label}</span>
    </button>
  )
}

/** An icon-only button. `label` is its tooltip and accessible name (written Mac-style; shown in this platform's keys). */
export function IconButton({
  label,
  active,
  size,
  children,
  className = '',
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { label: string; active?: boolean; size?: 'sm' }) {
  const text = shortcut(label)
  return (
    <button
      type="button"
      aria-label={text}
      title={text}
      aria-pressed={active}
      className={`icon-btn ${active ? 'active' : ''} ${size ?? ''} ${className}`}
      {...rest}
    >
      {children}
    </button>
  )
}

const watchedScrolls = new WeakSet<HTMLElement>()

function watchTabbedScroll(el: HTMLElement | null) {
  if (!isMobile || !el) return
  const scroller = el.closest<HTMLElement>('.sidebar-scroll[data-tabbed]')
  if (!scroller) return
  const update = () => {
    const more = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight > 4
    if (more) scroller.dataset.canScrollDown = 'true'
    else delete scroller.dataset.canScrollDown
  }
  update()
  if (watchedScrolls.has(scroller)) return
  watchedScrolls.add(scroller)
  scroller.addEventListener('scroll', update, { passive: true })
  const ro = new ResizeObserver(update)
  ro.observe(scroller)
  const mo = new MutationObserver(update)
  mo.observe(scroller, { childList: true, subtree: true, attributes: true, attributeFilter: ['hidden'] })
}

export function Section({
  title,
  actions,
  children,
  collapsible = false,
  defaultOpen = true,
  flush = false,
}: {
  title: ReactNode
  actions?: ReactNode
  children?: ReactNode
  collapsible?: boolean
  defaultOpen?: boolean
  flush?: boolean
}) {
  const [open, setOpen] = useState(defaultOpen)
  const ref = useRef<HTMLElement>(null)
  useEffect(() => {
    if (isMobile) watchTabbedScroll(ref.current)
  }, [open])
  return (
    <section ref={ref} className={`section ${open ? '' : 'collapsed'}`}>
      <header className="section-header">
        {collapsible ? (
          // The chevron follows the title, so collapsible titles line up with the others.
          <button type="button" className="section-title" onClick={() => setOpen(!open)} aria-expanded={open}>
            {title}
            <ChevronDown size={14} className="section-chevron" aria-hidden />
          </button>
        ) : (
          <span className="section-title">{title}</span>
        )}
        {actions}
      </header>
      {open && children && <div className={`section-body ${flush ? 'flush' : ''}`}>{children}</div>}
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
          title={shortcut(o.title ?? (typeof o.label === 'string' ? o.label : ''))}
          aria-label={shortcut(o.title ?? (typeof o.label === 'string' ? o.label : o.value))}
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
  suffix,
  step = 1,
  precision = 0,
  disabled,
  min,
  max,
}: {
  label: ReactNode
  value: number | null
  onCommit: (value: number) => void
  suffix?: string
  step?: number
  precision?: number
  disabled?: boolean
  min?: number
  max?: number
}) {
  const format = (v: number | null) => (v == null || Number.isNaN(v) ? '' : String(Number(v.toFixed(precision))))
  const [text, setText] = useState(format(value))
  const focused = useRef(false)

  useEffect(() => {
    if (!focused.current) setText(format(value))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value])

  const clamp = (v: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, v))
  const commit = (raw: string) => {
    const parsed = Number(raw.replace(/[^0-9.+-]/g, ''))
    if (raw.trim() === '' || Number.isNaN(parsed)) {
      setText(format(value))
      return
    }
    const next = clamp(parsed)
    setText(format(next))
    if (next !== value) onCommit(next)
  }

  return (
    <label className="field">
      <span className="field-label">{label}</span>
      <input
        value={text}
        disabled={disabled}
        inputMode="decimal"
        onFocus={(e) => {
          focused.current = true
          e.currentTarget.select()
        }}
        onBlur={(e) => {
          focused.current = false
          commit(e.currentTarget.value)
        }}
        onChange={(e) => setText(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            commit(e.currentTarget.value)
            e.currentTarget.blur()
          } else if (e.key === 'Escape') {
            setText(format(value))
            e.currentTarget.blur()
          } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
            e.preventDefault()
            const delta = (e.key === 'ArrowUp' ? step : -step) * (e.shiftKey ? 10 : 1)
            const next = clamp((value ?? 0) + delta)
            setText(format(next))
            onCommit(next)
          }
        }}
      />
      {suffix && <span className="field-suffix">{suffix}</span>}
    </label>
  )
}

/** A small whole number with − and + beside it: table rows and columns. */
export function Stepper({ label, value, min, max, onChange }: { label: string; value: number; min: number; max: number; onChange: (n: number) => void }) {
  return (
    <div className="stepper">
      <span className="field-label">{label}</span>
      <IconButton label={`Fewer ${label.toLowerCase()}`} size="sm" disabled={value <= min} onClick={() => onChange(value - 1)}>
        <Minus size={13} />
      </IconButton>
      <span className="stepper-value">{value}</span>
      <IconButton label={`More ${label.toLowerCase()}`} size="sm" disabled={value >= max} onClick={() => onChange(value + 1)}>
        <Plus size={13} />
      </IconButton>
    </div>
  )
}

/** The sizes − and + step through, as Pages and Keynote do. */
const FONT_SIZES = [6, 7, 8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 32, 36, 40, 44, 48, 54, 60, 66, 72, 80, 88, 96]

/** The next size up (`dir` 1) or down (-1) from `size`. */
export function stepFontSize(size: number, dir: 1 | -1): number {
  if (dir > 0) return FONT_SIZES.find((s) => s > size + 0.01) ?? Math.floor(size / 8) * 8 + 8
  const below = [...FONT_SIZES].reverse().find((s) => s < size - 0.01)
  return below ?? Math.max(1, Math.ceil(size) - 1)
}

/**
 * A font size in points. A computer types it in a NumberField; a phone steps it with − and +,
 * so the keyboard doesn't come up over the sheet.
 */
export function FontSizeField({ value, onCommit, min = 1, max = 400, precision = 1, step = 1, disabled }: { value: number | null; onCommit: (value: number) => void; min?: number; max?: number; precision?: number; step?: number; disabled?: boolean }) {
  if (!isMobile) return <NumberField label={<span className="faint">pt</span>} value={value} precision={precision} step={step} min={min} max={max} disabled={disabled} onCommit={onCommit} />
  const clamp = (v: number) => Math.min(max, Math.max(min, v))
  const shown = value == null ? '–' : String(Number(value.toFixed(precision)))
  return (
    <div className="stepper font-stepper">
      <IconButton label="Smaller" size="sm" onMouseDown={(e) => e.preventDefault()} disabled={disabled || (value != null && value <= min)} onClick={() => onCommit(clamp(stepFontSize(value ?? 12, -1)))}>
        <Minus size={14} />
      </IconButton>
      <span className="stepper-value">
        {shown} <span className="faint">pt</span>
      </span>
      <IconButton label="Bigger" size="sm" onMouseDown={(e) => e.preventDefault()} disabled={disabled || (value != null && value >= max)} onClick={() => onCommit(clamp(stepFontSize(value ?? 12, 1)))}>
        <Plus size={14} />
      </IconButton>
    </div>
  )
}

export function SelectField({
  label,
  value,
  options,
  onChange,
  disabled,
  placeholder,
}: {
  label?: ReactNode
  value: string | null
  options: { value: string; label: string }[]
  onChange: (value: string) => void
  disabled?: boolean
  placeholder?: string
}) {
  const known = value != null && options.some((o) => o.value === value)
  const select = useRef<HTMLSelectElement>(null)
  if (isMobile && label) {
    const shown = known ? options.find((o) => o.value === value)?.label : (value ?? placeholder ?? '—')
    return (
      <label className={`field field-row field-select-row ${disabled ? 'is-disabled' : ''}`}>
        <span className="field-label">{label}</span>
        <span className="field-value">{shown}</span>
        <ChevronsUpDown size={15} className="chevron" aria-hidden />
        <select ref={select} value={known ? value! : ''} disabled={disabled} onChange={(e) => onChange(e.currentTarget.value)}>
          {!known && <option value="">{value ?? placeholder ?? '—'}</option>}
          {options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      </label>
    )
  }
  return (
    <label
      className="field"
      onMouseDown={(e) => {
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
      <select ref={select} value={known ? value! : ''} disabled={disabled} onChange={(e) => onChange(e.currentTarget.value)}>
        {!known && <option value="">{value ?? placeholder ?? '—'}</option>}
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      {isMobile ? <ChevronsUpDown size={15} className="chevron" aria-hidden /> : <ChevronDown size={14} className="chevron" />}
    </label>
  )
}

export function ColorField({
  value,
  onChange,
  label,
  name = 'Custom color',
  disabled,
}: {
  value: string | null
  onChange: (hex: string) => void
  label?: string
  /** What a phone shows beside the color well, in place of the hex box. */
  name?: string
  disabled?: boolean
}) {
  const hex = normalizeHex(value)
  // Shown with its #, as hex colors are written everywhere else.
  const shown = hex ? `#${hex}` : ''
  const [text, setText] = useState(shown)
  useEffect(() => setText(shown), [shown])
  const well = (
    <span className="color-input" style={{ background: hex ? `#${hex}` : 'transparent' }}>
      <input
        type="color"
        disabled={disabled}
        aria-label={isMobile ? name : undefined}
        value={`#${hex ?? '000000'}`}
        onChange={(e) => onChange(e.currentTarget.value.slice(1).toUpperCase())}
      />
    </span>
  )
  // Nobody types hex on a phone: the well opens the system's color picker.
  if (isMobile) {
    return (
      <label className="field color-field-touch">
        {well}
        <span className="color-field-name">{name}</span>
      </label>
    )
  }
  return (
    <label className="field">
      {well}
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
    </label>
  )
}

/** One swatch palette in one fixed order across Word, Excel and PowerPoint. */
export const SWATCH_PALETTE: readonly string[] = ['000000', '6B6B70', 'FFFFFF', 'E5484D', 'F08C2E', '2FA36B', '4F8CFF', '8B5CF6']

/** Text colours every editor offers on a phone: same order as SWATCH_PALETTE. */
export const TEXT_COLORS: readonly string[] = SWATCH_PALETTE

/** A colour a ColorPicker offers: what it sets, how it shows, and its name for VoiceOver. */
export interface ColorChoice {
  value: string
  color: string
  name: string
}

/** Hex colours (without #) as ColorPicker's choices. */
export const hexChoices = (hexes: readonly string[]): ColorChoice[] => hexes.map((h) => ({ value: h, color: `#${h}`, name: `#${h}` }))

/**
 * A colour on a phone, the same in every editor: a row naming it ("Text color", "Highlight",
 * "Fill") with the current colour at its end, then one row of swatches across the sheet. With
 * `onCustom` the row opens the system's colour picker; `none` puts a None swatch first.
 */
export function ColorPicker({
  name,
  value,
  choices,
  onPick,
  onCustom,
  none,
  disabled,
}: {
  name: string
  /** The current choice's value (a hex colour without #, or a name), or null for none or mixed. */
  value: string | null
  choices: ColorChoice[]
  onPick: (value: string) => void
  onCustom?: (hex: string) => void
  none?: { label: string; active: boolean; onPick: () => void }
  disabled?: boolean
}) {
  const same = (a: string | null, b: string) => a != null && a.toLowerCase() === b.toLowerCase()
  const current = choices.find((c) => same(value, c.value))
  const hex = current ? null : normalizeHex(value)
  const shown = current?.color ?? (hex ? `#${hex}` : null)
  const well = <span className={`color-row-well ${shown ? '' : none?.active ? 'none' : 'empty'}`} style={shown ? { background: shown } : undefined} />
  return (
    <div className="color-picker">
      {onCustom ? (
        <label className="field color-row">
          <span className="color-row-name">{name}</span>
          {well}
          <ChevronRight size={16} className="chevron" aria-hidden />
          <input type="color" aria-label={name} disabled={disabled} value={`#${hex ?? normalizeHex(current?.color) ?? '000000'}`} onChange={(e) => onCustom(e.currentTarget.value.slice(1).toUpperCase())} />
        </label>
      ) : (
        <div className="field color-row">
          <span className="color-row-name">{name}</span>
          {well}
        </div>
      )}
      <div className="swatch-row" role="group" aria-label={name}>
        {none && (
          <button type="button" aria-label={none.label} aria-pressed={none.active} title={none.label} className={`swatch none ${none.active ? 'on' : ''}`} disabled={disabled} onMouseDown={(e) => e.preventDefault()} onClick={none.onPick} />
        )}
        {choices.map((c) => {
          const on = same(value, c.value)
          return (
            <button
              key={c.value}
              type="button"
              aria-label={c.name}
              aria-pressed={on}
              className={`swatch ${on ? 'on' : ''}`}
              style={{ background: c.color }}
              disabled={disabled}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => onPick(c.value)}
            />
          )
        })}
      </div>
    </div>
  )
}

export type TextAlign = 'left' | 'center' | 'right' | 'justify'

/**
 * Shared mobile text-style block across Word, Excel and PowerPoint:
 * font + size, B/I/U/S, alignment, and text colour (plus optional highlight toggle in Word),
 * all using the single swatch palette and unified selected token.
 */
export function TextStyleBlock({
  font,
  fonts,
  fontPlaceholder = 'Font',
  fontDisabled,
  onFont,
  size,
  sizeMin = 1,
  sizeMax = 400,
  sizeDisabled,
  onSize,
  bold,
  italic,
  underline,
  strike,
  onBold,
  onItalic,
  onUnderline,
  onStrike,
  boldLabel = 'Bold (⌘B)',
  italicLabel = 'Italic (⌘I)',
  underlineLabel = 'Underline (⌘U)',
  strikeLabel = 'Strikethrough',
  boldDisabled,
  italicDisabled,
  underlineDisabled,
  strikeDisabled,
  align,
  onAlign,
  justify = false,
  alignDisabled,
  color,
  onColor,
  colorDisabled,
  highlight,
}: {
  font: string | null
  fonts: readonly string[]
  fontPlaceholder?: string
  fontDisabled?: boolean
  onFont: (family: string) => void
  size: number | null
  sizeMin?: number
  sizeMax?: number
  sizeDisabled?: boolean
  onSize: (pt: number) => void
  bold: boolean
  italic: boolean
  underline: boolean
  strike: boolean
  onBold: () => void
  onItalic: () => void
  onUnderline: () => void
  onStrike: () => void
  boldLabel?: string
  italicLabel?: string
  underlineLabel?: string
  strikeLabel?: string
  boldDisabled?: boolean
  italicDisabled?: boolean
  underlineDisabled?: boolean
  strikeDisabled?: boolean
  align: TextAlign | null
  onAlign: (a: TextAlign) => void
  justify?: boolean
  alignDisabled?: boolean
  color: string | null
  onColor: (hex: string) => void
  colorDisabled?: boolean
  highlight?: {
    value: string | null
    choices: ColorChoice[]
    disabled?: boolean
    onPick: (value: string) => void
    onClear: () => void
  }
}) {
  const [colorTab, setColorTab] = useState<'text' | 'highlight'>('text')
  const mode = highlight ? colorTab : 'text'
  const textChoices = hexChoices(SWATCH_PALETTE)
  const textHex = normalizeHex(color)
  const textWell = textHex ? `#${textHex}` : null
  const hlCurrent = highlight?.choices.find((c) => highlight.value != null && c.value.toLowerCase() === highlight.value.toLowerCase())
  const alignOptions: { value: TextAlign; icon: ReactNode; title: string }[] = [
    { value: 'left', icon: <AlignLeft size={16} />, title: 'Align left' },
    { value: 'center', icon: <AlignCenter size={16} />, title: 'Center' },
    { value: 'right', icon: <AlignRight size={16} />, title: 'Align right' },
    ...(justify ? [{ value: 'justify' as const, icon: <AlignJustify size={16} />, title: 'Justify' }] : []),
  ]
  const keepCaret = (e: ReactMouseEvent) => e.preventDefault()

  return (
    <div className="text-style-block">
      <div className="docx-font-row">
        <SelectField
          value={font}
          placeholder={fontPlaceholder}
          disabled={fontDisabled}
          options={fonts.map((f) => ({ value: f, label: f }))}
          onChange={onFont}
        />
        <FontSizeField value={size} min={sizeMin} max={sizeMax} disabled={sizeDisabled} onCommit={onSize} />
      </div>
      <div className="toggle-row text-style-marks" role="group" aria-label="Text style">
        <IconButton label={boldLabel} active={bold} disabled={boldDisabled} onMouseDown={keepCaret} onClick={onBold}>
          <span className="fmt-glyph fmt-b" aria-hidden="true">B</span>
        </IconButton>
        <IconButton label={italicLabel} active={italic} disabled={italicDisabled} onMouseDown={keepCaret} onClick={onItalic}>
          <span className="fmt-glyph fmt-i" aria-hidden="true">I</span>
        </IconButton>
        <IconButton label={underlineLabel} active={underline} disabled={underlineDisabled} onMouseDown={keepCaret} onClick={onUnderline}>
          <span className="fmt-glyph fmt-u" aria-hidden="true">U</span>
        </IconButton>
        <IconButton label={strikeLabel} active={strike} disabled={strikeDisabled} onMouseDown={keepCaret} onClick={onStrike}>
          <span className="fmt-glyph fmt-s" aria-hidden="true">S</span>
        </IconButton>
      </div>
      <Segmented value={align} onChange={onAlign} disabled={alignDisabled} options={alignOptions} />
      {highlight ? (
        <div className="color-picker color-picker-dual">
          <div className="segmented color-mode-tabs" role="tablist" aria-label="Color target">
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'text'}
              className={mode === 'text' ? 'on' : ''}
              onMouseDown={keepCaret}
              onClick={() => setColorTab('text')}
            >
              <span className={`color-tab-dot ${textWell ? '' : 'empty'}`} style={textWell ? { background: textWell } : undefined} />
              <span>Text color</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'highlight'}
              className={mode === 'highlight' ? 'on' : ''}
              onMouseDown={keepCaret}
              onClick={() => setColorTab('highlight')}
            >
              <span className={`color-tab-dot ${hlCurrent ? '' : 'none'}`} style={hlCurrent ? { background: hlCurrent.color } : undefined} />
              <span>Highlight</span>
            </button>
          </div>
          {mode === 'text' ? (
            <div className="swatch-row" role="group" aria-label="Text color">
              {textChoices.map((c) => {
                const on = textHex != null && textHex.toLowerCase() === c.value.toLowerCase()
                return (
                  <button
                    key={c.value}
                    type="button"
                    aria-label={c.name}
                    aria-pressed={on}
                    className={`swatch ${on ? 'on' : ''}`}
                    style={{ background: c.color }}
                    disabled={colorDisabled}
                    onMouseDown={keepCaret}
                    onClick={() => onColor(c.value)}
                  />
                )
              })}
              <label className="swatch swatch-custom" title="Custom color" aria-label="Custom text color">
                <input
                  type="color"
                  aria-label="Custom text color"
                  disabled={colorDisabled}
                  value={`#${textHex ?? '000000'}`}
                  onChange={(e) => onColor(e.currentTarget.value.slice(1).toUpperCase())}
                />
              </label>
            </div>
          ) : (
            <div className="swatch-row" role="group" aria-label="Highlight">
              <button
                type="button"
                aria-label="No highlight"
                aria-pressed={!highlight.value}
                title="No highlight"
                className={`swatch none ${!highlight.value ? 'on' : ''}`}
                disabled={highlight.disabled}
                onMouseDown={keepCaret}
                onClick={highlight.onClear}
              />
              {highlight.choices.map((c) => {
                const on = highlight.value != null && highlight.value.toLowerCase() === c.value.toLowerCase()
                return (
                  <button
                    key={c.value}
                    type="button"
                    aria-label={c.name}
                    aria-pressed={on}
                    className={`swatch ${on ? 'on' : ''}`}
                    style={{ background: c.color }}
                    disabled={highlight.disabled}
                    onMouseDown={keepCaret}
                    onClick={() => highlight.onPick(c.value)}
                  />
                )
              })}
            </div>
          )}
        </div>
      ) : (
        <ColorPicker name="Text color" value={textHex} choices={textChoices} disabled={colorDisabled} onPick={onColor} onCustom={onColor} />
      )}
    </div>
  )
}

export function normalizeHex(value: string | null | undefined): string | null {
  if (!value) return null
  let v = value.trim().replace(/^#/, '')
  if (/^[0-9a-f]{3}$/i.test(v)) v = v.replace(/./g, (c) => c + c)
  return /^[0-9a-f]{6}$/i.test(v) ? v.toUpperCase() : null
}

export interface MenuEntry {
  label: string
  icon?: ReactNode
  shortcut?: string
  onSelect: () => void
  separatorBefore?: boolean
  danger?: boolean
  disabled?: boolean
}

/**
 * A small popover menu anchored to a point or element. With `align: 'end'` its right edge sits at `x`.
 * Pass `opener`, the control that opened it, and the menu takes focus: the first item is focused,
 * Tab closes it, and closing hands focus back to `opener`. Without it focus stays where it was, as
 * the editors' context menus need. Arrow keys, Home and End move between items whenever focus is in the menu.
 */
export function PopoverMenu({
  anchor,
  items,
  onClose,
  opener,
}: {
  anchor: { x: number; y: number; align?: 'start' | 'end' }
  items: MenuEntry[]
  onClose: () => void
  opener?: HTMLElement | null
}) {
  const ref = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState(anchor)
  const managesFocus = opener != null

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
    const to =
      e.key === 'ArrowDown' ? (at + 1) % enabled.length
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
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return createPortal(
    <>
      <div className="menu-backdrop" onMouseDown={onClose} onContextMenu={(e) => (e.preventDefault(), onClose())} />
      <div className="menu" ref={ref} style={{ left: pos.x, top: pos.y }} role="menu" onKeyDown={onMenuKey}>
        {items.map((item, i) => (
          <div key={i}>
            {item.separatorBefore && <div className="menu-sep" />}
            <button
              type="button"
              role="menuitem"
              className={`menu-item ${item.danger ? 'danger' : ''}`}
              disabled={item.disabled}
              onClick={() => {
                onClose()
                item.onSelect()
              }}
            >
              {item.icon}
              <span className="label">{item.label}</span>
              <Kbd keys={item.shortcut} />
            </button>
          </div>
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
export function TableSizePicker(props: { onPick: (rows: number, cols: number) => void; max?: { rows: number; cols: number } }) {
  return isMobile ? <TableSizeSteppers {...props} /> : <TableSizeGrid {...props} />
}

/** A phone's table size: no pointer to sweep a grid with, so rows and columns are steppers. */
function TableSizeSteppers({ onPick, max = { rows: 20, cols: 10 } }: { onPick: (rows: number, cols: number) => void; max?: { rows: number; cols: number } }) {
  const [rows, setRows] = useState(3)
  const [cols, setCols] = useState(3)
  return (
    <div className="table-picker table-picker-touch">
      <div className="grid-2">
        <Stepper label="Rows" value={rows} min={1} max={max.rows} onChange={setRows} />
        <Stepper label="Columns" value={cols} min={1} max={max.cols} onChange={setCols} />
      </div>
      <Button variant="primary" block onClick={() => onPick(rows, cols)}>
        Insert {rows} × {cols} table
      </Button>
    </div>
  )
}

function TableSizeGrid({ onPick, max = { rows: 20, cols: 10 } }: { onPick: (rows: number, cols: number) => void; max?: { rows: number; cols: number } }) {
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

/** A shortcut, written Mac-style (⌘⇧K) and shown in this platform's keys. Renders nothing for an empty one. */
export function Kbd({ keys, className = '' }: { keys: string | null | undefined; className?: string }) {
  if (!keys) return null
  return <kbd className={`kbd ${className}`}>{shortcut(keys)}</kbd>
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
 * (leave it off if the panel handles its own keys). `placement: 'top'` sits a picker high up, like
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
  const close = useRef(onClose)
  close.current = onClose
  useEffect(() => {
    if (!closeOnEscape) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || !close.current) return
      e.preventDefault()
      close.current()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [closeOnEscape])
  return (
    <div
      className={`modal-backdrop modal-${placement} modal-dim-${dim} modal-layer-${layer} ${className}`}
      onMouseDown={(e) => e.target === e.currentTarget && onClose?.()}
    >
      {children}
    </div>
  )
}

/** A big clickable card with an icon, a title and a hint: Home's Open… and New … cards. */
export function ActionCard({
  icon,
  title,
  hint,
  keys,
  className = '',
  onClick,
}: {
  icon: ReactNode
  title: ReactNode
  hint?: ReactNode
  keys?: string | null
  className?: string
  onClick: () => void
}) {
  return (
    <button type="button" className={`action-card ${className}`} onClick={onClick}>
      {icon}
      <span className="action-card-text">
        <strong>{title}</strong>
        {hint && <span className="muted">{hint}</span>}
      </span>
      <Kbd keys={keys} />
    </button>
  )
}

/** A compact action in a list of them: icon, title and hint on one line (Home's New panel). */
export function ActionRow({ icon, title, hint, label, onClick }: { icon: ReactNode; title: ReactNode; hint?: ReactNode; label?: string; onClick: () => void }) {
  return (
    <button type="button" className="action-row" aria-label={label} onClick={onClick}>
      {icon}
      <span className="action-row-text">
        <strong>{title}</strong>
        {hint && <span className="muted">{hint}</span>}
      </span>
    </button>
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

/**
 * An iOS-style form row: a 17pt label on the left and the value, input, stepper or disclosure
 * chevron on the right. Shared across mobile inspectors and available for sheets (Join, Share).
 */
export function FormRow({
  label,
  children,
  className = '',
  as: Tag = 'div',
}: {
  label: ReactNode
  children: ReactNode
  className?: string
  as?: 'div' | 'label'
}) {
  return (
    <Tag className={`field form-row ${className}`}>
      <span className="field-label">{label}</span>
      <span className="form-row-control">{children}</span>
    </Tag>
  )
}

/** A text input in the field style, with an optional leading icon (a search box, a name). */
export function TextField({ icon, label, className = '', ...rest }: InputHTMLAttributes<HTMLInputElement> & { icon?: ReactNode; label?: ReactNode }) {
  return (
    <label className={`field ${isMobile && label ? 'field-row' : ''} ${className}`}>
      {icon}
      {label && <span className="field-label">{label}</span>}
      <input spellCheck={false} {...rest} />
    </label>
  )
}

/**
 * A row of pill tabs that filter what's below (Home's Recent filter). Each option can carry a
 * colour dot, e.g. its file type's colour.
 */
export function PillTabs<T extends string>({
  value,
  options,
  onChange,
  label,
}: {
  value: T
  options: { value: T; label: ReactNode; color?: string }[]
  onChange: (value: T) => void
  label: string
}) {
  return (
    <div className="pill-tabs" role="tablist" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" role="tab" aria-selected={value === o.value} className={value === o.value ? 'on' : ''} onClick={() => onChange(o.value)}>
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
