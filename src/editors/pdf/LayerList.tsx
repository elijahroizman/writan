// A PDF's layers (optional content), each with a switch. Listing them reads a copy of the whole
// PDF, so they're listed when the section is opened, not when the PDF is.

import { useEffect, useState } from 'react'
import { Switch } from '../../components/ui'
import { BlockRow } from '../blocks'
import { isCancelled, Priority } from './engine/client'
import type { Layer, Layers } from './engine/protocol'
import type { DocStore } from './engine/store'

/**
 * The layers. Switching one changes what's shown and printed, not the file. `changes` are the
 * layers that differ from the file.
 */
export function LayerList({ store, changes, onChange }: { store: DocStore; changes: Layers; onChange: (changes: Layers) => void }) {
  const [layers, setLayers] = useState<Layer[] | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let live = true
    store.engine.call('layers', [], { priority: Priority.text }).then(
      (l) => live && setLayers(l),
      (err) => live && !isCancelled(err) && setFailed(true),
    )
    return () => {
      live = false
    }
  }, [store])

  if (failed) return <p className="ed-empty">The layers of this PDF couldn’t be read.</p>
  if (!layers) return null
  if (!layers.length) return <p className="ed-empty">No layers</p>
  return (
    <div className="pdf-layers" role="group" aria-label="Layers">
      {layers.map((l) => {
        const name = l.name || 'Unnamed layer'
        return (
          <BlockRow
            key={l.id}
            end={
              <Switch
                label={`Show ${name}`}
                checked={changes[l.id] ?? l.shown}
                onChange={(on) => {
                  // Only what differs from the file: a layer switched back is left as the file has it.
                  const { [l.id]: _, ...rest } = changes
                  onChange(on === l.shown ? rest : { ...rest, [l.id]: on })
                }}
              />
            }
          >
            <span className="pdf-layer-name" title={name}>
              {name}
            </span>
          </BlockRow>
        )
      })}
    </div>
  )
}
