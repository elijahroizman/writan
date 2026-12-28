// Where new sparklines go and what they show.

import { useState } from 'react'
import { Button, Modal, Segmented, TextField } from '../../components/ui'
import type { SparkKind } from '../../engine/sheets/sparks'

export const SPARK_KINDS: { value: SparkKind; label: string }[] = [
  { value: 'line', label: 'Line' },
  { value: 'column', label: 'Column' },
  { value: 'winLoss', label: 'Win/loss' },
]

/** `onInsert` gives why it can't, if it can't. */
export default function SparkDialog({ data: from, to: into, onInsert, onClose }: { data: string; to: string; onInsert: (data: string, to: string, kind: SparkKind) => string | null; onClose: () => void }) {
  const [kind, setKind] = useState<SparkKind>('line')
  const [data, setData] = useState(from)
  const [to, setTo] = useState(into)
  const [error, setError] = useState<string | null>(null)
  const go = () => {
    const why = onInsert(data, to, kind)
    if (why) setError(why)
    else onClose()
  }
  return (
    <Modal onClose={onClose} closeOnEscape layer="dialog">
      <form
        className="sort-dialog pivot-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Insert sparklines"
        onKeyDown={(e) => e.key !== 'Escape' && e.key !== 'Tab' && e.stopPropagation()}
        onSubmit={(e) => {
          e.preventDefault()
          go()
        }}
      >
        <h2>Insert sparklines</h2>
        <Segmented value={kind} options={SPARK_KINDS} onChange={setKind} />
        <TextField label="Data" aria-label="Data" value={data} placeholder="B2:F6" onChange={(e) => setData(e.currentTarget.value)} />
        <TextField label="Put them in" aria-label="Put them in" value={to} placeholder="G2:G6" onChange={(e) => setTo(e.currentTarget.value)} />
        {error && <p className="ed-empty" role="alert">{error}</p>}
        <div className="filter-buttons">
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" type="submit" disabled={!data.trim() || !to.trim()}>
            Insert
          </Button>
        </div>
      </form>
    </Modal>
  )
}
