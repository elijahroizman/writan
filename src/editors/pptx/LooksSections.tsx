import { memo, useMemo } from 'react'
import { Section, Switch } from '../../components/ui'
import type { FillLook, Looks, LooksPatch } from '../../engine/looks'
import { useEngineSelector } from '../../engine/selector'
import type { Element, SlidesEngine } from '../../engine/slides/engine'
import { pickImages } from '../../lib/platform'
import { useTabbedSidebars } from '../../state/settings'
import { BlockRow, Count } from '../blocks'
import { EffectFields, FillFields, LineFields } from '../shapes/LookFields'
import { loadImage } from './loadImage'
import { useThemeColors } from './themeColors'

/** Asks for a picture to fill something with, and gives its media id. */
export async function pickPicture(engine: SlidesEngine): Promise<string | null> {
  const [file] = await pickImages({ multiple: false })
  if (!file) return null
  const { bytes, type } = await loadImage(file, engine)
  return engine.disposed ? null : engine.doc.addPicture(bytes, type)
}

/** What's behind everything, and a way back to what it would have. */
export function BackgroundFields({ engine, indexes, fixed }: { engine: SlidesEngine; indexes: number[]; fixed?: boolean }) {
  const tabbed = useTabbedSidebars()
  const { own, color, fill, master } = engine.background(indexes[0])
  const theme = useThemeColors(engine)
  const set = (fill: FillLook | null) => {
    const cmd = { cmd: 'background', indexes, fill }
    if (engine.commandsHere) engine.run(cmd)
    else void engine.loadCommands().then(() => !engine.disposed && engine.run(cmd))
  }
  return (
    <>
      <FillFields
        label="Background"
        look={fill}
        kinds={['color', 'gradient', 'pattern', 'picture']}
        placeholder="Theme"
        accent={engine.themeAt(indexes[0]).colors.accent1}
        shown={color ?? '#FFFFFF'}
        theme={theme}
        pickPicture={() => pickPicture(engine)}
        onChange={set}
        onReset={fixed ? undefined : own ? () => set(null) : null}
      />
      {!fixed && !tabbed && <BlockRow end={<Switch label="Master’s shapes" checked={master} onChange={(show) => engine.run({ cmd: 'masterShapes', indexes, show })} />}>Master’s shapes</BlockRow>}
    </>
  )
}

/** The fill, line and effects of everything selected. */
export const LooksSections = memo(function LooksSections({ engine, elements }: { engine: SlidesEngine; elements: Element[] }) {
  const json = useEngineSelector(engine, (e) => e.looksJson(), '')
  const looks = useMemo(() => (json ? (JSON.parse(json) as Looks) : null), [json])
  const theme = useThemeColors(engine)
  if (!looks) return null
  const accent = engine.themeAt(engine.state.active).colors.accent1
  const run = (patch: LooksPatch) => {
    const cmd = { cmd: 'looks', patch }
    if (engine.commandsHere) engine.run(cmd)
    else void engine.loadCommands().then(() => !engine.disposed && engine.run(cmd))
  }
  const lines = elements.every((el) => el.type === 'connector')
  // What has ends for an arrowhead.
  const ends = elements.some((el) => el.type === 'connector' || /^arc$|brac/i.test(el.preset ?? ''))
  const { effects } = looks
  return (
    <>
      <Section title={lines ? 'Line' : 'Fill & line'} actions={elements.length > 1 ? <Count n={elements.length} /> : undefined}>
        {!lines && (
          <FillFields
            label="Fill"
            look={looks.fill}
            accent={accent}
            pickPicture={() => pickPicture(engine)}
            onChange={(fill) => run({ fill })}
            theme={theme}
          />
        )}
        <LineFields look={looks.line} ends={ends} accent={accent} theme={theme} onChange={(line) => run({ line })} />
      </Section>
      <Section title="Effects" collapsible defaultOpen={!!effects && Object.values(effects).some(Boolean)}>
        <EffectFields look={effects} accent={accent} theme={theme} onChange={(effects) => run({ effects })} />
      </Section>
    </>
  )
})
