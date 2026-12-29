// Where new sparklines go and what they show.

import { useState } from 'react'
import { Segmented, TextField } from '../../components/ui'
import type { SparkKind } from '../../engine/sheets/sparks'
import { Box } from './Box'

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
    <Box stays title="Insert sparklines" ok="Insert" ready={!!data.trim() && !!to.trim()} onOk={go} onClose={onClose}>
      <Segmented value={kind} options={SPARK_KINDS} onChange={setKind} />
      <TextField label="Data" aria-label="Data" value={data} placeholder="B2:F6" onChange={(e) => setData(e.currentTarget.value)} />
      <TextField label="Put them in" aria-label="Put them in" value={to} placeholder="G2:G6" onChange={(e) => setTo(e.currentTarget.value)} />
      {error && <p className="ed-empty" role="alert">{error}</p>}
    </Box>
  )
}
