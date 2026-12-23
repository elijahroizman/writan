/** Dashes and gaps in turn, in line widths: DrawingML's presets, and CSS's two for a line that isn't a border. As `dashes` in crates/office-engine/src/html.rs. */
const DASHES: Record<string, number[]> = {
  dash: [4, 3],
  lgDash: [8, 3],
  dashDot: [4, 3, 1, 3],
  lgDashDot: [8, 3, 1, 3],
  lgDashDotDot: [8, 3, 1, 3, 1, 3],
  dot: [1, 3],
  sysDash: [3, 1],
  sysDot: [1, 1],
  sysDashDot: [3, 1, 1, 1],
  sysDashDotDot: [3, 1, 1, 1, 1, 1],
  dashed: [3, 2],
  dotted: [1, 1],
}

/** The dashes and gaps of a line `width` wide, none when it's solid. */
export const dashes = (dash: string | undefined, width: number): number[] => (DASHES[dash ?? ''] ?? []).map((d) => d * width)
