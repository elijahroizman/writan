// The lines Word has for borders, by its names, and how wide one has to be to look like itself: Word gives
// those a width of their own too. In eighths of a point.

export const LINES: { value: string; label: string; size?: number }[] = [
  { value: 'single', label: 'Solid' },
  { value: 'dotted', label: 'Dotted' },
  { value: 'dashSmallGap', label: 'Dashed, close' },
  { value: 'dashed', label: 'Dashed' },
  { value: 'dotDash', label: 'Dash dot' },
  { value: 'dotDotDash', label: 'Dash dot dot' },
  { value: 'double', label: 'Double' },
  { value: 'triple', label: 'Triple' },
  { value: 'thinThickSmallGap', label: 'Thick, thin inside', size: 24 },
  { value: 'thickThinSmallGap', label: 'Thin, thick inside', size: 24 },
  { value: 'thinThickThinSmallGap', label: 'Thin, thick, thin', size: 24 },
  { value: 'thinThickMediumGap', label: 'Thick, thin inside, apart', size: 24 },
  { value: 'thickThinMediumGap', label: 'Thin, thick inside, apart', size: 24 },
  { value: 'thinThickThinMediumGap', label: 'Thin, thick, thin, apart', size: 24 },
  { value: 'thinThickLargeGap', label: 'Thick, thin inside, wide apart', size: 24 },
  { value: 'thickThinLargeGap', label: 'Thin, thick inside, wide apart', size: 24 },
  { value: 'thinThickThinLargeGap', label: 'Thin, thick, thin, wide apart', size: 24 },
  { value: 'wave', label: 'Wave', size: 6 },
  { value: 'doubleWave', label: 'Double wave', size: 6 },
  { value: 'dashDotStroked', label: 'Dash dot, striped', size: 24 },
  { value: 'threeDEmboss', label: 'Raised', size: 24 },
  { value: 'threeDEngrave', label: 'Engraved', size: 24 },
  { value: 'outset', label: 'Outset', size: 24 },
  { value: 'inset', label: 'Inset', size: 24 },
]
