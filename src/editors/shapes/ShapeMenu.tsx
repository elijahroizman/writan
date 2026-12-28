import type { ReactNode } from 'react'
import { PopoverMenu } from '../../components/ui'
import type { MenuEntry } from '../../components/ui'
import type { DrawnChoice, ShapeChoice, ShapeGroup } from './shapes'

/** Each preset's outline as the engine draws it (`geometry::outlines` in Rust): its paths, whether each is filled and drawn along. */
type Outlines = Record<string, [path: string, filled: boolean, drawn: boolean][]>

const WIDTH = 18
const HEIGHT = 14
let outlines: Outlines | null = null

/** An arrowhead at a corner of the picture, along the line that ends there. */
function head(preset: string, start: boolean) {
  const [dx, dy] = preset === 'straightConnector1' ? [0.79, 0.61] : [1, 0]
  const [x, y, by] = start ? [0, 0, 4.5] : [WIDTH, HEIGHT, -4.5]
  const side = (s: number) => `${x + by * (dx * 0.8 - s * dy * 0.6)},${y + by * (dy * 0.8 + s * dx * 0.6)}`
  return `M${side(1)}L${x},${y}L${side(-1)}`
}

const Icon = ({ children }: { children: ReactNode }) => (
  <svg width={WIDTH + 4} height={HEIGHT + 4} viewBox={`-2 -2 ${WIDTH + 4} ${HEIGHT + 4}`} fill="none" stroke="currentColor" strokeLinejoin="round" aria-hidden>
    {children}
  </svg>
)

function ShapeIcon({ shape: { preset, ends } }: { shape: ShapeChoice }) {
  // Lines, which a new one isn't filled as either.
  const open = /^arc$|brac/i.test(preset)
  return (
    <Icon>
      {outlines?.[preset]?.map(([d, filled, drawn], i) => <path key={i} d={d} fill={filled && !open ? 'currentColor' : 'none'} fillOpacity={0.14} stroke={drawn ? undefined : 'none'} />)}
      {ends?.map((on, i) => on && <path key={i} d={head(preset, i === 0)} />)}
    </Icon>
  )
}

/** Office's gallery of shapes, for a new one or to change one. `draw` gives the engine's outlines of them in a box. */
export function ShapeMenu({ anchor, groups, draw, onPick, onDraw, onClose }: {
  anchor: { x: number; y: number }
  groups: ShapeGroup[]
  draw: (width: number, height: number) => string
  onPick: (shape: ShapeChoice, group: ShapeGroup) => void
  onDraw?: (drawn: DrawnChoice) => void
  onClose: () => void
}) {
  outlines ??= JSON.parse(draw(WIDTH, HEIGHT)) as Outlines
  const items = groups.flatMap((group) => [
    ...group.shapes.map<MenuEntry>((shape, i) => ({ label: shape.label, icon: <ShapeIcon shape={shape} />, heading: i ? undefined : group.label, onSelect: () => onPick(shape, group) })),
    ...(group.drawn ?? []).map<MenuEntry>((drawn) => ({ label: drawn.label, icon: <Icon><path d={drawn.icon} /></Icon>, onSelect: () => onDraw?.(drawn) })),
  ])
  return <PopoverMenu anchor={anchor} items={items} columns={10} onClose={onClose} />
}
