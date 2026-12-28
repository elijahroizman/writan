// The controls for fills, lines and effects, for the inspectors of all three Office editors.

import { Image as ImageIcon, Trash2 } from 'lucide-react'
import { useRef, useState, type ReactNode } from 'react'
import { Button, ColorField, IconButton, NumberField, SelectField, Switch } from '../../components/ui'
import type { BevelLook, EffectsLook, FillLook, GradientLook, HeadLook, LineLook, PictureLook, SolidLook, TileLook } from '../../engine/looks'
import { Act, ActGrid, BlockRow } from '../blocks'
import { across, asSolidAs, BEVELS, DASHES, FROM, GRADIENTS, HEADS, HEAD_SIZES, isSolid, LIGHTS, mainColor, MATERIALS, newGradient, opacityOf, PATTERNS, presetOf, REFLECTIONS, ROTATIONS, SHADOWS, TILE_ALIGN, TILE_FLIP, UNTURNED, withOpacity } from './looks'
import './looks.css'

/** A color and how solid it is. */
function Tint({ hex, label, onChange }: { hex: string; label: string; onChange: (hex: string) => void }) {
  return (
    <div className="ed-pair end-wide tint">
      <ColorField value={hex.slice(0, 7)} label={label} onChange={(to) => onChange(asSolidAs(hex, to))} />
      <NumberField label="Opacity" suffix="%" value={opacityOf(hex)} min={0} max={100} onCommit={(v) => onChange(withOpacity(hex, v))} />
    </div>
  )
}

/** A gradient's colors along it: click to add one, drag to move it, and Delete to take it away. */
function GradientStops({ look, onChange }: { look: GradientLook; onChange: (look: GradientLook) => void }) {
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
            aria-label={`Color ${i + 1}, ${color} at ${pos}%`}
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
      <Tint hex={hex} label="Color" onChange={(to) => change([place, to])} />
      <div className="ed-pair with-button">
        <NumberField label="Position" suffix="%" value={moving ?? place} min={0} max={100} onCommit={(v) => change([v, hex])} />
        <IconButton label="Remove color" disabled={look.stops.length <= 2} onClick={remove}>
          <Trash2 size={15} />
        </IconButton>
      </div>
    </>
  )
}

function GradientFields({ look, onChange }: { look: GradientLook; onChange: (look: GradientLook) => void }) {
  return (
    <>
      <GradientStops look={look} onChange={onChange} />
      <div className="ed-pair">
        <SelectField value={look.path ?? 'linear'} options={GRADIENTS} onChange={(kind) => onChange({ ...look, path: kind === 'linear' ? undefined : (kind as GradientLook['path']), from: 'center' })} />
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
  const tiled = (patch: Partial<TileLook>) => onChange({ ...look, tile: { ...tile!, ...patch } })
  return (
    <>
      <div className="ed-pair">
        <Act icon={<ImageIcon size={15} />} label="Change" title="Choose another picture" onClick={onPick} />
        <NumberField label="Opacity" suffix="%" value={look.alpha} min={0} max={100} onCommit={(alpha) => onChange({ ...look, alpha })} />
      </div>
      <BlockRow end={<Switch label="Tile" checked={!!tile} onChange={(on) => onChange({ ...look, tile: on ? WHOLE_TILE : undefined })} />}>Tile</BlockRow>
      {tile ? (
        <>
          <div className="ed-pair">
            <NumberField label="X" suffix="pt" precision={1} value={tile.x} onCommit={(x) => tiled({ x })} />
            <NumberField label="Y" suffix="pt" precision={1} value={tile.y} onCommit={(y) => tiled({ y })} />
            <NumberField label="W" suffix="%" precision={1} min={1} value={tile.width} onCommit={(width) => tiled({ width })} />
            <NumberField label="H" suffix="%" precision={1} min={1} value={tile.height} onCommit={(height) => tiled({ height })} />
          </div>
          <SelectField label="Start" value={tile.align} options={TILE_ALIGN} onChange={(align) => tiled({ align })} />
          <SelectField value={tile.flip} options={TILE_FLIP} onChange={(flip) => tiled({ flip: flip as TileLook['flip'] })} />
        </>
      ) : (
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
 * A fill of any kind. `kinds` leaves out those that can't be, `accent` and `plain` are colors to start with, and `pickPicture`
 * asks for a picture and gives its media id. `swatches` goes under a plain color.
 */
export function FillFields({ label, look, onChange, kinds, placeholder = 'Mixed', accent, plain = '#FFFFFF', shown, pickPicture, onReset, swatches }: {
  label: string
  look: FillLook | null
  onChange: (look: FillLook) => void
  kinds?: FillLook['kind'][]
  placeholder?: string
  accent: string
  plain?: string
  /** The color it has though it isn't its own, such as a slide's from its layout. */
  shown?: string | null
  pickPicture?: () => Promise<string | null>
  /** Gives it back what it would have without a fill of its own, or null when it hasn't one. Without this there's no button for it. */
  onReset?: (() => void) | null
  swatches?: (value: string | null, pick: (hex: string) => void) => ReactNode
}) {
  // A web page may open its file chooser only on a click, so there's a button until a picture is chosen.
  const [choosing, setChoosing] = useState(false)
  const kind = choosing ? 'picture' : (look?.kind ?? null)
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
    else if (to === 'pattern') set({ kind: 'pattern', preset: 'pct20', fore: accent, back: main.slice(0, 7).toUpperCase() === accent.toUpperCase() ? plain : main })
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
        <SelectField label={label} value={kind} placeholder={placeholder} options={kinds ? KINDS.filter((k) => kinds.includes(k.value as FillLook['kind'])) : KINDS} onChange={change} />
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
      {!choosing && look?.kind === 'color' && <Tint hex={look.hex} label={`${label} color`} onChange={(hex) => set({ kind: 'color', hex })} />}
      {!choosing && !look && <ColorField value={color} label={`${label} color`} onChange={pickColor} />}
      {(kind === 'color' || kind === 'none' || !kind) && swatches?.(color?.slice(0, 7) ?? null, pickColor)}
      {!choosing && look?.kind === 'gradient' && <GradientFields look={look} onChange={set} />}
      {!choosing && look?.kind === 'pattern' && (
        <>
          <SelectField value={look.preset} options={PATTERNS} onChange={(preset) => set({ ...look, preset })} />
          <div className="ed-pair">
            <ColorField value={look.fore.slice(0, 7)} label="Lines" onChange={(hex) => set({ ...look, fore: asSolidAs(look.fore, hex) })} />
            <ColorField value={look.back.slice(0, 7)} label="Behind them" onChange={(hex) => set({ ...look, back: asSolidAs(look.back, hex) })} />
          </div>
        </>
      )}
      {kind === 'picture' &&
        (look?.kind === 'picture' ? (
          <PictureFields look={look} onChange={set} onPick={() => void pick()} />
        ) : (
          <ActGrid columns={1}>
            <Act icon={<ImageIcon size={15} />} label="Choose picture" onClick={() => void pick()} />
          </ActGrid>
        ))}
      {(look?.kind === 'gradient' || look?.kind === 'picture') && !choosing && label === 'Fill' && (
        <BlockRow end={<Switch label="Turn with shape" checked={look.turns} onChange={(turns) => set({ ...look, turns })} />}>Turn with shape</BlockRow>
      )}
    </>
  )
}

/** A line: its color, width and dashes, and with `ends`, its arrowheads. */
export function LineFields({ look, ends, accent, onChange }: { look: LineLook | null; ends: boolean; accent: string; onChange: (patch: Partial<LineLook>) => void }) {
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
      <FillFields label="Line" look={look?.fill ?? null} kinds={['none', 'color', 'gradient']} accent={accent} onChange={(fill) => onChange({ fill })} />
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
export function EffectFields({ look, accent, onChange }: { look: EffectsLook | null; accent: string; onChange: (patch: Partial<EffectsLook>) => void }) {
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
          <Tint hex={shadow.color} label="Shadow color" onChange={(color) => onChange({ shadow: { ...shadow, color } })} />
          <div className="ed-pair">
            {points('Blur', shadow.blur, (blur) => onChange({ shadow: { ...shadow, blur } }))}
            {points('Distance', shadow.distance, (distance) => onChange({ shadow: { ...shadow, distance } }))}
            <NumberField label="∠" suffix="°" value={shadow.angle} onCommit={(angle) => onChange({ shadow: { ...shadow, angle: ((angle % 360) + 360) % 360 } })} />
            {!shadow.inner && (
              <NumberField
                label="Size"
                suffix="%"
                min={1}
                max={200}
                value={shadow.scale[0]}
                // It keeps its proportions.
                onCommit={(size) => onChange({ shadow: { ...shadow, scale: [size, (shadow.scale[1] * size) / (shadow.scale[0] || 100)] } })}
              />
            )}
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
      {glow && <Tint hex={glow.color} label="Glow color" onChange={(color) => onChange({ glow: { ...glow, color } })} />}
    </>
  )
}

/** A shape's bevel, how it's turned, its depth and contour, and what it's made of. */
export function SolidFields({ look, accent, onChange }: { look: SolidLook | null; accent: string; onChange: (patch: Partial<SolidLook>) => void }) {
  const NONE = { value: 'none', label: 'None' }
  const { camera, rotation = [0, 0, 0] } = look ?? {}
  const turned = !!look && (camera !== UNTURNED.camera || rotation.some(Boolean))
  const same = (r: (typeof ROTATIONS)[number]) => r.camera === camera && r.rotation.every((a, i) => Math.abs(a - rotation[i]) < 0.05)
  const preset = !look ? null : turned ? (ROTATIONS.find(same)?.camera ?? null) : 'none'
  const points = (label: string, value: number | null, set: (v: number) => void, most = 1584) => <NumberField label={label} suffix="pt" min={0} max={most} precision={1} value={value} onCommit={set} />
  const bevelOf = (side: 'bevel' | 'bottom', label: string) => {
    const bevel = look?.[side] ?? null
    const set = (to: BevelLook | null) => onChange({ [side]: to })
    return (
      <>
        <SelectField
          label={label}
          value={!look ? null : (bevel?.kind ?? 'none')}
          placeholder="Mixed"
          options={[NONE, ...BEVELS]}
          onChange={(kind) => set(kind === 'none' ? null : { width: 6, height: 6, ...bevel, kind })}
        />
        {bevel && (
          <div className="ed-pair">
            {points('W', bevel.width, (width) => set(width ? { ...bevel, width } : null))}
            {points('H', bevel.height, (height) => set(height ? { ...bevel, height } : null))}
          </div>
        )}
      </>
    )
  }
  const angle = (i: number, label: string) => <NumberField label={label} suffix="°" precision={1} value={rotation[i]} onCommit={(v) => onChange({ rotation: rotation.map((a, n) => (n === i ? ((v % 360) + 360) % 360 : a)) as SolidLook['rotation'] })} />
  return (
    <>
      {bevelOf('bevel', 'Bevel')}
      {bevelOf('bottom', 'Back bevel')}
      <SelectField
        label="Rotation"
        value={preset}
        placeholder={look ? 'Custom' : 'Mixed'}
        options={[NONE, ...ROTATIONS.map((r) => ({ value: r.camera, label: r.label }))]}
        onChange={(to) => {
          const r = ROTATIONS.find((r) => r.camera === to)
          onChange(r ? { camera: r.camera, rotation: r.rotation, lens: 45 } : UNTURNED)
        }}
      />
      {look && (
        <>
          <div className="ed-pair">
            {angle(0, 'X')}
            {angle(1, 'Y')}
            {angle(2, 'Z')}
            {camera?.startsWith('perspective') && <NumberField label="Lens" suffix="°" min={0.1} max={120} precision={1} value={look.lens} onCommit={(lens) => onChange({ lens })} />}
          </div>
        </>
      )}
      <div className="ed-pair">
        {points('Depth', look && look.depth, (depth) => onChange({ depth }))}
        {look && look.depth > 0 ? <ColorField value={look.depthColor?.slice(0, 7) ?? null} label="As filled" onChange={(hex) => onChange({ depthColor: `#${hex}` })} /> : <span />}
        {points('Contour', look && look.contour, (contour) => onChange(contour && !look?.contourColor ? { contour, contourColor: accent } : { contour }))}
        {look && look.contour > 0 ? <ColorField value={look.contourColor?.slice(0, 7) ?? null} label="Black" onChange={(hex) => onChange({ contourColor: `#${hex}` })} /> : <span />}
      </div>
      {look && isSolid(look) && (
        <>
          <SelectField label="Material" value={look.material} options={MATERIALS} onChange={(material) => onChange({ material })} />
          <div className="ed-pair end-wide">
            <NumberField label="∠" suffix="°" value={look.lightAngle} onCommit={(v) => onChange({ lightAngle: ((v % 360) + 360) % 360 })} />
            <SelectField label="Light" value={look.light} options={LIGHTS} onChange={(light) => onChange({ light })} />
          </div>
        </>
      )}
    </>
  )
}
