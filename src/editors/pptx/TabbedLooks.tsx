// Fill, line and effects for TabbedInspector.tsx.

import { memo, useMemo } from 'react'
import { Section } from '../../components/ui'
import type { Looks, LooksPatch } from '../../engine/looks'
import { useEngineSelector } from '../../engine/selector'
import type { Element, SlidesEngine } from '../../engine/slides/engine'
import { Count } from '../blocks'
import { EffectFields, FillFields, LineFields } from '../shapes/LookFields'
import { pickPicture } from './LooksSections'
import { useThemeColors } from './themeColors'

/** How everything selected looks, and what changes it. */
function useLooks(engine: SlidesEngine) {
  const json = useEngineSelector(engine, (e) => e.looksJson(), '')
  const looks = useMemo(() => (json ? (JSON.parse(json) as Looks) : null), [json])
  const theme = useThemeColors(engine)
  const run = (patch: LooksPatch) => {
    const cmd = { cmd: 'looks', patch }
    if (engine.commandsHere) engine.run(cmd)
    else void engine.loadCommands().then(() => !engine.disposed && engine.run(cmd))
  }
  return { looks, theme, run, accent: engine.themeAt(engine.state.active).colors.accent1 }
}

/** The fill and line of everything selected. */
export const LooksSection = memo(function LooksSection({ engine, elements }: { engine: SlidesEngine; elements: Element[] }) {
  const { looks, theme, run, accent } = useLooks(engine)
  if (!looks) return null
  const lines = elements.every((el) => el.type === 'connector')
  // What has ends for an arrowhead.
  const ends = elements.some((el) => el.type === 'connector' || /^arc$|brac/i.test(el.preset ?? ''))
  return (
    <Section
      title={lines ? 'Line' : 'Fill & line'}
      actions={elements.length > 1 && <Count n={elements.length} />}
    >
      {!lines && <FillFields label="Fill" look={looks.fill} accent={accent} pickPicture={() => pickPicture(engine)} onChange={(fill) => run({ fill })} theme={theme} />}
      <LineFields look={looks.line} ends={ends} accent={accent} theme={theme} onChange={(line) => run({ line })} />
    </Section>
  )
})

/** The shadow, reflection, glow and soft edges of everything selected. */
export const EffectsSection = memo(function EffectsSection({ engine }: { engine: SlidesEngine }) {
  const { looks, theme, run, accent } = useLooks(engine)
  if (!looks) return null
  return (
    <Section title="Effects">
      <EffectFields look={looks.effects} accent={accent} theme={theme} onChange={(effects) => run({ effects })} />
    </Section>
  )
})
