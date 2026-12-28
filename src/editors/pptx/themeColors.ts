import { useMemo } from 'react'
import { useEngineSelector } from '../../engine/selector'
import type { SlidesEngine } from '../../engine/slides/engine'
import type { ThemeColors } from '../../lib/themeColors'

/** The theme's colors to pick from, as the slide, layout or master shown has them. */
export function useThemeColors(engine: SlidesEngine): ThemeColors {
  const json = useEngineSelector(engine, (e) => e.doc.themeColors(e.state.active), '[]')
  return useMemo(() => JSON.parse(json) as ThemeColors, [json])
}
