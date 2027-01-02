import type { MenuEntry } from '../../components/ui'
import { PopoverMenu } from '../../components/ui'
import type { LayoutInfo } from '../../engine/slides/engine'
import { NEW_SLIDE_TEMPLATES, templateLabel, type TemplateId } from './templates'

type Box = [x: number, y: number, w: number, h: number, title?: 1]
const TITLE: Box = [5, 5, 54, 5, 1]
/** Where each kind of layout has its boxes, on a slide of 64 by 36, by the names PowerPoint's files use. */
const BOXES: Record<string, Box[]> = {
  title: [[12, 11, 40, 7, 1], [18, 21, 28, 4]],
  obj: [TITLE, [5, 13, 54, 18]],
  secHead: [[5, 14, 40, 7, 1], [5, 24, 30, 4]],
  twoObj: [TITLE, [5, 13, 26, 18], [33, 13, 26, 18]],
  twoTxTwoObj: [TITLE, [5, 13, 26, 3], [33, 13, 26, 3], [5, 18, 26, 13], [33, 18, 26, 13]],
  titleOnly: [TITLE],
  blank: [],
  objTx: [[5, 7, 20, 7, 1], [5, 16, 20, 14], [28, 7, 31, 23]],
  picTx: [[5, 7, 20, 7, 1], [5, 16, 20, 14], [28, 7, 31, 23]],
  vertTx: [TITLE, [5, 13, 54, 18]],
  vertTitleAndTx: [[49, 5, 10, 26, 1], [5, 5, 41, 26]],
  quote: [[10, 11, 44, 8, 1], [22, 23, 20, 3]],
}
const KIND: Record<TemplateId, string> = { titleAndContent: 'obj', title: 'title', sectionHeader: 'secHead', twoContent: 'twoObj', comparison: 'twoTxTwoObj', titleOnly: 'titleOnly', quote: 'quote', closing: 'title', blank: 'blank' }

function Picture({ kind }: { kind: string | null }) {
  return (
    <svg className="layout-picture" viewBox="0 0 64 36" aria-hidden>
      <rect width="64" height="36" rx="2.5" className="paper" />
      {(BOXES[kind ?? ''] ?? BOXES.obj).map(([x, y, w, h, title], i) => (
        <rect key={i} x={x} y={y} width={w} height={h} rx="1" className={title ? 'title' : 'box'} />
      ))}
    </svg>
  )
}

/** The slides to add: Writan's ready-made ones, and the presentation's own layouts. */
export function NewSlideMenu({ anchor, readyMade, layouts, onTemplate, onLayout, onClose }: {
  anchor: { x: number; y: number }
  readyMade: boolean
  layouts: readonly LayoutInfo[]
  onTemplate: (template: TemplateId) => void
  onLayout: (path: string) => void
  onClose: () => void
}) {
  const both = readyMade && layouts.length > 0
  const items: MenuEntry[] = [
    ...(readyMade ? NEW_SLIDE_TEMPLATES : []).map((template, i) => ({ label: templateLabel(template), icon: <Picture kind={KIND[template]} />, heading: both && !i ? 'Ready-made' : undefined, onSelect: () => onTemplate(template) })),
    ...layouts.map((l, i) => ({ label: l.name, icon: <Picture kind={l.type} />, heading: both && !i ? 'This presentation’s layouts' : undefined, onSelect: () => onLayout(l.path) })),
  ]
  return <PopoverMenu anchor={anchor} items={items} columns={3} named onClose={onClose} />
}
