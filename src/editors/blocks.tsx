import type { ButtonHTMLAttributes, ReactNode } from 'react'
import { Fragment } from 'react'
import { Paintbrush } from 'lucide-react'
import { IconButton, normalizeHex, ThemeColorsButton } from '../components/ui'
import type { ThemeColors } from '../lib/themeColors'
import { copyFormat, pasteFormat, startPainting, stopPainting, usePainter, type Painted } from '../engine/painter'
import type { SidebarKind } from '../state/settings'
import { useSettings } from '../state/settings'
import './blocks.css'

/** Renders an editor's inspector sections in the configured order, skipping hidden blocks. */
export function InspectorBlocks({ kind, blocks }: { kind: SidebarKind; blocks: Partial<Record<string, ReactNode>> }) {
  const config = useSettings((s) => s.sidebars[kind])
  const hidden = new Set(config.hidden)
  return (
    <>
      {config.order.map((id) => {
        if (hidden.has(id)) return null
        const node = blocks[id]
        return node == null || node === false ? null : <Fragment key={id}>{node}</Fragment>
      })}
    </>
  )
}

/** A quiet icon + label row, laid out two to a line in an `ActGrid` (Insert, page actions). */
export function Act({
  icon,
  label,
  active,
  end,
  className = '',
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & { icon: ReactNode; label: ReactNode; active?: boolean; end?: ReactNode }) {
  return (
    <button type="button" className={`act ${active ? 'on' : ''} ${className}`} aria-pressed={active} {...rest}>
      {icon}
      <span className="act-label">{label}</span>
      {end}
    </button>
  )
}

/** `fit` sizes the first column to its labels, leaving the second the rest, for long labels on the right. */
export function ActGrid({ children, columns = 2, fit }: { children: ReactNode; columns?: 1 | 2 | 3; fit?: boolean }) {
  return <div className={`act-grid ${columns === 1 ? 'one' : columns === 3 ? 'three' : ''} ${fit ? 'fit' : ''}`}>{children}</div>
}

/** A row of icon buttons that share the block's width. */
export function Tools({ children, label }: { children: ReactNode; label?: string }) {
  return (
    <div className="block-tools" role={label ? 'group' : undefined} aria-label={label}>
      {children}
    </div>
  )
}

/** Copies the selection's formatting for the next one. A double-click keeps it on until it's clicked again or Escape. */
export function FormatPainter({ engine }: { engine: Painted | null }) {
  const on = usePainter((s) => !!engine && s.painting?.kind === engine.kind)
  return (
    <IconButton
      label="Format painter"
      title="Format painter (double-click to keep it on)"
      active={on}
      disabled={!engine}
      onMouseEnter={() => void engine?.loadCommands().catch(() => {})}
      onMouseDown={(e) => e.preventDefault() /* keep the selection */}
      onClick={(e) => {
        if (!engine) return
        if (e.detail === 2) startPainting(engine, 'off')
        else if (on) stopPainting()
        else startPainting(engine, 'once')
      }}
    >
      <Paintbrush size={15} />
    </IconButton>
  )
}

/** What the painter's shortcuts do in an editor. */
export function painterActions(engine: () => Painted | null) {
  const over = (act: (engine: Painted) => boolean) => () => {
    const e = engine()
    return !!e && act(e)
  }
  return { 'format.copy': over(copyFormat), 'format.paste': over(pasteFormat), 'format.painter': over((e) => startPainting(e, 'once')) }
}

/** The gray count at the right of a block's head. */
export function Count({ n }: { n: number | null | undefined }) {
  return n ? <span className="block-count">{n}</span> : null
}

/** A label with a control at its right end, such as a switch. */
export function BlockRow({ children, end }: { children: ReactNode; end: ReactNode }) {
  return (
    <div className="block-row">
      <span>{children}</span>
      {end}
    </div>
  )
}

/** Color dots: a few presets, the current one ringed in blue, and a custom color. With a document's `theme` it offers those colors too, as a `ColorField` does. */
export function ColorDots({
  value,
  colors,
  onChange,
  label,
  theme,
  disabled,
  children,
}: {
  value: string | null | undefined
  colors: { hex: string; name: string }[]
  theme?: ThemeColors
  onChange: (hex: string) => void
  label: string
  disabled?: boolean
  children?: ReactNode
}) {
  const hex = normalizeHex(value)
  const preset = colors.some((c) => c.hex === hex)
  return (
    <div className="color-dots" role="group" aria-label={label}>
      {colors.map((c) => (
        <button
          key={c.hex}
          type="button"
          className={`color-dot ${hex === c.hex ? 'on' : ''}`}
          style={{ background: `#${c.hex}` }}
          title={c.name}
          aria-label={`${label}: ${c.name}`}
          aria-pressed={hex === c.hex}
          disabled={disabled}
          onMouseDown={(e) => e.preventDefault() /* keep the selection */}
          onClick={() => onChange(c.hex)}
        />
      ))}
      <PickDot value={hex} shown={!!hex && !preset} title={hex && !preset ? `#${hex}` : 'Other color'} label={`${label}: other color`} disabled={disabled} onChange={onChange} />
      {theme && <ThemeColorsButton theme={theme} value={value} disabled={disabled} onPick={onChange} />}
      <span className="grow" />
      {children}
    </div>
  )
}

/** A color dot that opens the color picker. */
export function PickDot({ value, shown = true, picked = shown, title, label, disabled, onChange }: { value: string | null; shown?: boolean; picked?: boolean; title: string; label: string; disabled?: boolean; onChange: (hex: string) => void }) {
  return (
    <label className={`color-dot custom ${picked ? 'on' : ''}`} title={title} style={shown ? { background: `#${value}` } : undefined}>
      <input type="color" aria-label={label} disabled={disabled} value={`#${value ?? '000000'}`} onChange={(e) => onChange(e.currentTarget.value.slice(1).toUpperCase())} />
    </label>
  )
}

/** Dots for a set of named colors, each opening the color picker. */
export function NamedColors({ label, colors, onChange }: { label: string; colors: { key: string; name: string; hex: string }[]; onChange: (key: string, hex: string) => void }) {
  return (
    <div className="color-dots named" role="group" aria-label={label}>
      {colors.map((c) => (
        <PickDot key={c.key} value={normalizeHex(c.hex)} shown picked={false} title={c.name} label={c.name} onChange={(hex) => onChange(c.key, hex)} />
      ))}
    </div>
  )
}

/** Word's standard font colors, the ones people reach for. */
export const TEXT_COLORS = [
  { hex: '000000', name: 'Black' },
  { hex: '1F3864', name: 'Dark blue' },
  { hex: '2F5496', name: 'Blue' },
  { hex: '548235', name: 'Green' },
  { hex: 'C00000', name: 'Red' },
  { hex: '7F7F7F', name: 'Gray' },
]

/** An icon button that picks a color, with the current color in a bar under the icon. */
export function ColorButton({ value, onChange, label, icon, disabled }: { value: string | null | undefined; onChange: (hex: string) => void; label: string; icon: ReactNode; disabled?: boolean }) {
  const hex = normalizeHex(value)
  return (
    <label className={`icon-btn color-btn ${disabled ? 'disabled' : ''}`} title={hex ? `${label}: #${hex}` : label}>
      {icon}
      <span className="color-btn-bar" style={{ background: hex ? `#${hex}` : 'transparent' }} />
      <input type="color" aria-label={label} disabled={disabled} value={`#${hex ?? '000000'}`} onChange={(e) => onChange(e.currentTarget.value.slice(1).toUpperCase())} />
    </label>
  )
}

/** One of a list to pick from in a dialog. */
export function PickRow({ active, children, ...rest }: Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className' | 'type'> & { active: boolean }) {
  return (
    <button type="button" className={`list-item ${active ? 'active' : ''}`} aria-pressed={active} {...rest}>
      {children}
    </button>
  )
}

/** Styles to pick, each by a small picture of it. */
export function LookGrid({ label, looks, scroll }: { label: string; looks: { id: string; name: string; label?: string; on: boolean; picture: ReactNode; onPick: () => void }[]; scroll?: boolean }) {
  return (
    <div className={`table-looks ${scroll ? 'ed-table-looks' : ''}`} role="group" aria-label={label}>
      {looks.map((l) => (
        <button key={l.id} type="button" title={l.name} aria-label={l.label ?? l.name} aria-pressed={l.on} className={`table-look ${l.on ? 'on' : ''}`} onMouseDown={(e) => e.preventDefault() /* keep the selection */} onClick={l.onPick}>
          {l.picture}
        </button>
      ))}
    </div>
  )
}
