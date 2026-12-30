// The controls for how a shape's text looks, on a slide and on a sheet.

import { AlignCenter, AlignJustify, AlignLeft, AlignRight, Bold, Italic, Strikethrough, Underline } from 'lucide-react'
import type { ComponentProps, ReactNode } from 'react'
import { ColorDots, ColorPicks, TEXT_COLORS, ToolRow, Tools } from '../blocks'
import { IconButton, normalizeHex, NumberField, Segmented, SelectField } from '../../components/ui'
import type { ThemeColors } from '../../lib/themeColors'
import { withKeys } from '../../state/shortcuts'

export interface TextLook {
  fontFamily?: string | null
  fontSize?: number | null
  bold?: boolean | null
  italic?: boolean | null
  underline?: boolean | null
  strikethrough?: boolean | null
  color?: string | null
  align?: Align | null
}

const MARKS = [
  { key: 'bold', label: withKeys('Bold', 'text.bold'), icon: <Bold size={15} /> },
  { key: 'italic', label: withKeys('Italic', 'text.italic'), icon: <Italic size={15} /> },
  { key: 'underline', label: withKeys('Underline', 'text.underline'), icon: <Underline size={15} /> },
  { key: 'strikethrough', label: 'Strikethrough', icon: <Strikethrough size={15} /> },
] as const
type Align = 'left' | 'center' | 'right' | 'justify'
const ALIGNS: { value: Align; icon: ReactNode; title: string }[] = [
  { value: 'left', icon: <AlignLeft size={15} />, title: 'Align left' },
  { value: 'center', icon: <AlignCenter size={15} />, title: 'Center' },
  { value: 'right', icon: <AlignRight size={15} />, title: 'Align right' },
  { value: 'justify', icon: <AlignJustify size={15} />, title: 'Justify' },
]

/** `before` and `after` are more buttons beside bold and the like, and `beside` one at the end of the colors. */
export function TextFields({ look, theme, fonts, marks, beside, highlight, onChange }: { look: TextLook; theme?: ThemeColors; fonts: readonly string[]; /** Groups of tools after bold and the rest. */ marks?: ReactNode; /** Groups of tools beside the alignment. */ beside?: ReactNode; highlight?: ComponentProps<typeof ColorPicks>['picks'][number]; onChange: (patch: { [K in keyof TextLook]?: NonNullable<TextLook[K]> }) => void }) {
  const hex = normalizeHex(look.color)
  return (
    <>
      <div className="ed-font-row">
        <SelectField value={look.fontFamily ?? null} placeholder="Mixed fonts" options={fonts.map((f) => ({ value: f, label: f }))} onChange={(fontFamily) => onChange({ fontFamily })} />
        <NumberField label={<span className="sr-label">Font size</span>} value={look.fontSize ?? null} precision={1} min={1} max={400} onCommit={(fontSize) => onChange({ fontSize })} />
      </div>
      <ToolRow>
        <Tools label="Style">
          {MARKS.map(({ key, label, icon }) => (
            <IconButton key={key} label={label} active={!!look[key]} onMouseDown={(e) => e.preventDefault()} onClick={() => onChange({ [key]: !look[key] })}>
              {icon}
            </IconButton>
          ))}
        </Tools>
        {marks}
      </ToolRow>
      <ToolRow>
        <Segmented value={look.align ?? null} onChange={(align) => onChange({ align })} options={ALIGNS} />
        {beside}
      </ToolRow>
      <ColorPicks
        picks={[
          { label: 'Color', color: hex ? `#${hex}` : null, colors: <ColorDots value={look.color} colors={TEXT_COLORS} label="Text color" theme={theme} onChange={(hex) => onChange({ color: `#${hex}` })} /> },
          ...(highlight ? [highlight] : []),
        ]}
      />
    </>
  )
}
