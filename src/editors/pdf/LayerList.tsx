// A PDF's layers (optional content), each with a switch. They're read from the file when the section
// is opened, not when the PDF is.

import { useEffect, useState } from 'react'
import { Switch } from '../../components/ui'
import { BlockRow } from '../blocks'
import { isCancelled, Priority } from './engine/client'
import type { Layer, Layers } from './engine/protocol'
import type { DocStore } from './engine/store'

/** `from` with `layer` switched, and turned on, the others it can't show with turned off. */
function switched(layers: Layer[], from: Layers, layer: Layer, on: boolean): Layers {
  const next = { ...from }
  const set = (l: Layer, shown: boolean) => {
    // Only what differs from the file: a layer switched back is left as the file has it.
    if (shown === l.shown) delete next[l.id]
    else next[l.id] = shown
  }
  set(layer, on)
  if (on) for (const other of layers) if (layer.others?.includes(other.id) && !other.locked) set(other, false)
  return next
}

/**
 * The layers. Switching one changes what's shown and printed, not the file. `changes` are the
 * layers that differ from the file. `pages` changes with the pages, which can bring layers of their own.
 */
export function LayerList({ store, pages, changes, onChange }: { store: DocStore; pages: string; changes: Layers; onChange: (change: (from: Layers) => Layers) => void }) {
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
  }, [store, pages])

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
                disabled={l.locked}
                onChange={(on) => onChange((from) => switched(layers, from, l, on))}
              />
            }
          >
            <span className="pdf-layer-name" title={l.locked ? `${name}: the PDF doesn’t let this layer be switched` : name}>
              {name}
            </span>
          </BlockRow>
        )
      })}
    </div>
  )
}
