// The controls for fills, lines and effects, for the inspectors of all three Office editors.

import { Image as ImageIcon, Trash2 } from 'lucide-react'
import { useRef, useState, type ReactNode } from 'react'
import { Button, ColorField, IconButton, NumberField, SelectField, Switch } from '../../components/ui'
import type { ThemeColors } from '../../lib/themeColors'
import type { EffectsLook, FillLook, GradientLook, HeadLook, LineLook, PictureLook, TileLook } from '../../engine/looks'
import { Act, ActGrid, BlockRow } from '../blocks'
import { across, asSolidAs, CELL_PATTERNS, DASHES, FROM, GRADIENTS, HEADS, HEAD_SIZES, mainColor, newGradient, opacityOf, PATTERNS, presetOf, REFLECTIONS, SHADOWS, withOpacity } from './looks'
import './looks.css'

/** A color and how solid it is, which one in a cell of Excel always is. */
function Tint({ hex, label, theme, cell, onChange }: { hex: string; label: string; theme?: ThemeColors; cell?: boolean; onChange: (hex: string) => void }) {
  if (cell) return <ColorField value={hex} label={label} theme={theme} onChange={(to) => onChange(`#${to}`)} />
  return (
    <div className="ed-pair end-wide tint">
      <ColorField value={hex} label={label} theme={theme} onChange={(to) => onChange(asSolidAs(hex, to))} />
      <NumberField label="Opacity" suffix="%" value={opacityOf(hex)} min={0} max={100} onCommit={(v) => onChange(withOpacity(hex, v))} />
    </div>
  )
}

/** A gradient's colors along it: click to add one, drag to move it, and Delete to take it away. */
function GradientStops({ look, theme, cell, onChange }: { look: GradientLook; theme?: ThemeColors; cell?: boolean; onChange: (look: GradientLook) => void }) {
  const bar = useRef<HTMLDivElement>(null)
  const [picked, setPicked] = useState(0)
  const [moving, setMoving] = useState<number | null>(null)
  const at = Math.min(picked, look.stops.length - 1)
  const [place, hex] = look.stops[at]
  const change = (stop: [number, string]) => {
    const stops = look.stops.map((s, i) => (i === at ? stop : s)).sort((a, b) => a[0] - b[0])
    setPicked(stops.indexOf(stop))
    onChange({ ...look, stops })
  }
  const remove = () => {
    if (look.stops.length <= 2) return
    setPicked(Math.max(0, at - 1))
    onChange({ ...look, stops: look.stops.filter((_, i) => i !== at) })
  }
  const along = (x: number) => {
    const r = bar.current!.getBoundingClientRect()
    return Math.round(Math.min(1, Math.max(0, (x - r.left) / r.width)) * 100)
  }
  const add = (x: number) => {
    // PowerPoint's own limit.
    if (look.stops.length >= 10) return
    const to = along(x)
    const near = look.stops.reduce((a, b) => (Math.abs(b[0] - to) < Math.abs(a[0] - to) ? b : a))
    const stop: [number, string] = [to, near[1]]
    const stops = [...look.stops, stop].sort((a, b) => a[0] - b[0])
    setPicked(stops.indexOf(stop))
    onChange({ ...look, stops })
  }
  return (
    <>
      <div className="stops" ref={bar} title="Click to add a color" onClick={(e) => e.target === e.currentTarget && add(e.clientX)}>
        <div className="stops-bar" style={{ backgroundImage: across(look) }} />
        {look.stops.map(([pos, color], i) => (
          <button
            key={i}
            type="button"
            className={`stop ${i === at ? 'on' : ''}`}
            aria-label={`Color ${i + 1}, ${color.slice(0, 7)} at ${pos}%`}
            aria-pressed={i === at}
            style={{ left: `${i === at && moving !== null ? moving : pos}%`, background: color.slice(0, 7) }}
            onPointerDown={(e) => {
              setPicked(i)
              e.currentTarget.setPointerCapture(e.pointerId)
            }}
            onPointerMove={(e) => e.buttons === 1 && i === at && setMoving(along(e.clientX))}
            onPointerUp={() => {
              if (moving !== null && moving !== place) change([moving, hex])
              setMoving(null)
            }}
            onPointerCancel={() => setMoving(null)}
            onKeyDown={(e) => {
              const by = { ArrowLeft: -1, ArrowRight: 1 }[e.key]
              if (by) change([Math.min(100, Math.max(0, place + by * (e.shiftKey ? 10 : 1))), hex])
              else if (e.key === 'Delete' || e.key === 'Backspace') remove()
              else return
              e.preventDefault()
            }}
          />
        ))}
      </div>
      <Tint hex={hex} label="Color" theme={theme} cell={cell} onChange={(to) => change([place, to])} />
      <div className="ed-pair with-button">
        <NumberField label="Position" suffix="%" value={moving ?? place} min={0} max={100} onCommit={(v) => change([v, hex])} />
        <IconButton label="Remove color" disabled={look.stops.length <= 2} onClick={remove}>
          <Trash2 size={15} />
        </IconButton>
      </div>
    </>
  )
}

function GradientFields({ look, theme, cell, onChange }: { look: GradientLook; theme?: ThemeColors; cell?: boolean; onChange: (look: GradientLook) => void }) {
  return (
    <>
      <GradientStops look={look} theme={theme} cell={cell} onChange={onChange} />
      <div className="ed-pair">
        <SelectField value={look.path ?? 'linear'} options={cell ? GRADIENTS.filter((g) => g.value === 'linear' || g.value === 'rect') : GRADIENTS} onChange={(kind) => onChange({ ...look, path: kind === 'linear' ? undefined : (kind as GradientLook['path']), from: 'center' })} />
        {!look.path && <NumberField label="∠" suffix="°" value={look.angle} onCommit={(angle) => onChange({ ...look, angle: ((angle % 360) + 360) % 360 })} />}
        {(look.path === 'circle' || look.path === 'rect') && <SelectField value={look.from} options={FROM} onChange={(from) => onChange({ ...look, from: from as GradientLook['from'] })} />}
      </div>
    </>
  )
}

const WHOLE_TILE: TileLook = { x: 0, y: 0, width: 100, height: 100, align: 'tl', flip: 'none' }

function PictureFields({ look, onChange, onPick }: { look: PictureLook; onChange: (look: PictureLook) => void; onPick: () => void }) {
  const { tile, offsets } = look
  const side = (i: number, label: string) => <NumberField label={label} suffix="%" precision={1} value={offsets[i]} onCommit={(v) => onChange({ ...look, offsets: offsets.map((o, n) => (n === i ? v : o)) as PictureLook['offsets'] })} />
  return (
    <>
      <div className="ed-pair">
        <Act icon={<ImageIcon size={15} />} label="Change" title="Choose another picture" onClick={onPick} />
        <NumberField label="Opacity" suffix="%" value={look.alpha} min={0} max={100} onCommit={(alpha) => onChange({ ...look, alpha })} />
      </div>
      <BlockRow end={<Switch label="Tile" checked={!!tile} onChange={(on) => onChange({ ...look, tile: on ? WHOLE_TILE : undefined })} />}>Tile</BlockRow>
      {!tile && (
        <div className="ed-pair">
          {side(0, 'Left')}
          {side(2, 'Right')}
          {side(1, 'Top')}
          {side(3, 'Bottom')}
        </div>
      )}
    </>
  )
}

const KINDS = [
  { value: 'none', label: 'None' },
  { value: 'color', label: 'Color' },
  { value: 'gradient', label: 'Gradient' },
  { value: 'pattern', label: 'Pattern' },
  { value: 'picture', label: 'Picture' },
]

/**
 * A fill of any kind. `kinds` leaves out those there's no control for, whose name shows for one that has it, `accent` and `plain` are colors to start with, and `pickPicture`
 * asks for a picture and gives its media id. `theme` has the document's colors to offer, and `swatches` goes under a plain color.
 * `cell` offers what Excel has for a cell: solid colors, patterns of its own, and gradients across or out from a corner or the center.
 */
export function FillFields({ label, look, onChange, kinds, placeholder = 'Mixed', accent, plain = '#FFFFFF', shown, theme, cell, pickPicture, onReset, swatches }: {
  label: string
  look: FillLook | null
  onChange: (look: FillLook) => void
  kinds?: FillLook['kind'][]
  placeholder?: string
  accent: string
  plain?: string
  /** The color it has though it isn't its own, such as a slide's from its layout. */
  shown?: string | null
  theme?: ThemeColors
  cell?: boolean
  pickPicture?: () => Promise<string | null>
  /** Gives it back what it would have without a fill of its own, or null when it hasn't one. Without this there's no button for it. */
  onReset?: (() => void) | null
  swatches?: (value: string | null, pick: (hex: string) => void) => ReactNode
}) {
  // A web page may open its file chooser only on a click, so there's a button until a picture is chosen.
  const [choosing, setChoosing] = useState(false)
  const kind = choosing ? 'picture' : (look?.kind ?? null)
  const offered = kinds ? KINDS.filter((k) => kinds.includes(k.value as FillLook['kind'])) : KINDS
  const shows = (of: FillLook['kind']) => !choosing && kind === of && offered.some((k) => k.value === of)
  const set = (to: FillLook) => {
    setChoosing(false)
    onChange(to)
  }
  const pick = async () => {
    const media = await pickPicture?.()
    if (!media) return
    set(look?.kind === 'picture' ? { ...look, media } : { kind: 'picture', media, alpha: 100, offsets: [0, 0, 0, 0], turns: true })
  }
  const change = (to: string) => {
    const main = mainColor(look, shown ?? accent)
    if (to === 'none') set({ kind: 'none' })
    else if (to === 'color') set({ kind: 'color', hex: main })
    else if (to === 'gradient') set(newGradient(main, main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : accent))
    else if (to === 'pattern') set({ kind: 'pattern', preset: cell ? 'lightUp' : 'pct20', fore: accent, back: main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : main })
    else {
      setChoosing(true)
      void pick()
    }
  }
  const color = look?.kind === 'color' ? look.hex : look ? null : (shown ?? null)
  const pickColor = (hex: string) => set({ kind: 'color', hex: color ? asSolidAs(color, hex) : `#${hex}` })
  return (
    <>
      <div className={onReset !== undefined ? 'docx-color-row' : undefined}>
        <SelectField label={label} value={offered.some((k) => k.value === kind) ? kind : null} placeholder={KINDS.find((k) => k.value === kind)?.label ?? placeholder} options={offered} onChange={change} />
        {onReset !== undefined && (
          <Button
            disabled={!onReset}
            title={`Use the ${label.toLowerCase()} it would have`}
            onClick={() => {
              setChoosing(false)
              onReset?.()
            }}
          >
            Reset
          </Button>
        )}
      </div>
      {!choosing && look?.kind === 'color' && <Tint hex={look.hex} label={`${label} color`} theme={theme} cell={cell} onChange={(hex) => set({ kind: 'color', hex })} />}
      {!choosing && !look && <ColorField value={color} label={`${label} color`} theme={theme} onChange={pickColor} />}
      {(kind === 'color' || kind === 'none' || !kind) && swatches?.(color, pickColor)}
      {shows('gradient') && look?.kind === 'gradient' && <GradientFields look={look} theme={theme} cell={cell} onChange={set} />}
      {!choosing && look?.kind === 'pattern' && (
        <>
          <SelectField value={look.preset} options={cell ? CELL_PATTERNS : PATTERNS} onChange={(preset) => set({ ...look, preset })} />
          <div className="ed-pair">
            <ColorField value={look.fore} label="Lines" theme={theme} onChange={(hex) => set({ ...look, fore: asSolidAs(look.fore, hex) })} />
            <ColorField value={look.back} label="Behind them" theme={theme} onChange={(hex) => set({ ...look, back: asSolidAs(look.back, hex) })} />
          </div>
        </>
      )}
      {(choosing || shows('picture')) &&
        (look?.kind === 'picture' ? (
          <PictureFields look={look} onChange={set} onPick={() => void pick()} />
        ) : (
          <ActGrid columns={1}>
            <Act icon={<ImageIcon size={15} />} label="Choose picture" onClick={() => void pick()} />
          </ActGrid>
        ))}
      {(look?.kind === 'gradient' || look?.kind === 'picture') && !choosing && label === 'Fill' && !cell && (
        <BlockRow end={<Switch label="Turn with shape" checked={look.turns} onChange={(turns) => set({ ...look, turns })} />}>Turn with shape</BlockRow>
      )}
    </>
  )
}

/** A line: its color, width and dashes, and with `ends`, its arrowheads. */
export function LineFields({ look, ends, accent, theme, onChange }: { look: LineLook | null; ends: boolean; accent: string; theme?: ThemeColors; onChange: (patch: Partial<LineLook>) => void }) {
  const head = (which: 'start' | 'end', label: string) => {
    const now = look?.[which]
    const set = (patch: Partial<HeadLook>) => onChange({ [which]: { kind: 'none', width: 'med', length: 'med', ...now, ...patch } })
    return (
      <div className="ed-pair">
        <SelectField label={label} value={now?.kind ?? null} placeholder="Mixed" options={HEADS} onChange={(kind) => set({ kind: kind as HeadLook['kind'] })} />
        {now && now.kind !== 'none' && (
          <SelectField
            value={`${now.width} ${now.length}`}
            options={HEAD_SIZES}
            onChange={(size) => {
              const [width, length] = size.split(' ') as [HeadLook['width'], HeadLook['length']]
              set({ width, length })
            }}
          />
        )}
      </div>
    )
  }
  return (
    <>
      <FillFields label="Line" look={look?.fill ?? null} kinds={['none', 'color']} accent={accent} theme={theme} onChange={(fill) => onChange({ fill })} />
      {look?.fill.kind !== 'none' && (
        <>
          <div className="ed-pair">
            <NumberField label="Width" suffix="pt" value={look?.width ?? null} min={0} max={1584} step={0.5} precision={2} onCommit={(width) => onChange(width > 0 ? { width } : { fill: { kind: 'none' } })} />
            <SelectField value={look?.dash ?? null} placeholder="Mixed" options={DASHES} onChange={(dash) => onChange({ dash })} />
          </div>
          {ends && head('start', 'Start')}
          {ends && head('end', 'End')}
        </>
      )}
    </>
  )
}

/** A shape's shadow, reflection, glow and soft edges. */
export function EffectFields({ look, accent, theme, onChange }: { look: EffectsLook | null; accent: string; theme?: ThemeColors; onChange: (patch: Partial<EffectsLook>) => void }) {
  const { shadow, reflection, glow, soft } = look ?? { shadow: null, reflection: null, glow: null, soft: null }
  const NONE = { value: 'none', label: 'None' }
  const named = (presets: { label: string }[]) => [NONE, ...presets.map(({ label }) => ({ value: label, label }))]
  const value = <T extends object>(presets: { label: string; look: T }[], of: T | null) => (!look ? null : of ? presetOf(presets, of) : 'none')
  const points = (label: string, now: number | null, set: (v: number) => void) => <NumberField label={label} suffix="pt" min={0} max={200} precision={1} value={now} onCommit={set} />
  return (
    <>
      <SelectField
        label="Shadow"
        value={value(SHADOWS, shadow)}
        placeholder={look ? 'Custom' : 'Mixed'}
        options={named(SHADOWS)}
        onChange={(to) => onChange({ shadow: SHADOWS.find((s) => s.label === to)?.look ?? null })}
      />
      {shadow && (
        <>
          <Tint hex={shadow.color} label="Shadow color" theme={theme} onChange={(color) => onChange({ shadow: { ...shadow, color } })} />
          <div className="ed-pair">
            {points('Blur', shadow.blur, (blur) => onChange({ shadow: { ...shadow, blur } }))}
            {points('Distance', shadow.distance, (distance) => onChange({ shadow: { ...shadow, distance } }))}
            <NumberField label="∠" suffix="°" value={shadow.angle} onCommit={(angle) => onChange({ shadow: { ...shadow, angle: ((angle % 360) + 360) % 360 } })} />
          </div>
        </>
      )}
      <SelectField
        label="Reflection"
        value={value(REFLECTIONS, reflection)}
        placeholder={look ? 'Custom' : 'Mixed'}
        options={named(REFLECTIONS)}
        onChange={(to) => onChange({ reflection: REFLECTIONS.find((r) => r.label === to)?.look ?? null })}
      />
      {reflection && (
        <div className="ed-pair">
          <NumberField label="Opacity" suffix="%" min={0} max={100} value={reflection.alpha} onCommit={(alpha) => onChange({ reflection: { ...reflection, alpha } })} />
          <NumberField label="Size" suffix="%" min={0} max={100} precision={1} value={reflection.size} onCommit={(size) => onChange({ reflection: { ...reflection, size } })} />
          {points('Blur', reflection.blur, (blur) => onChange({ reflection: { ...reflection, blur } }))}
          {points('Distance', reflection.distance, (distance) => onChange({ reflection: { ...reflection, distance } }))}
        </div>
      )}
      <div className="ed-pair">
        {points('Glow', look && (glow?.size ?? 0), (size) => onChange({ glow: size ? { color: glow?.color ?? withOpacity(accent, 40), size } : null }))}
        {points('Soft edges', look && (soft ?? 0), (size) => onChange({ soft: size || null }))}
      </div>
      {glow && <Tint hex={glow.color} label="Glow color" theme={theme} onChange={(color) => onChange({ glow: { ...glow, color } })} />}
    </>
  )
}
