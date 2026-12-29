// Picking the fields to add slicers for, or a timeline.

import { useState } from 'react'
import { Checkbox, Segmented } from '../../components/ui'
import { Box } from './Box'

export default function SlicerDialog({ name, fields, onInsert, onClose }: { name: string; fields: [name: string, dates: boolean][]; onInsert: (fields: string[], timeline: boolean) => void; onClose: () => void }) {
  const [picked, setPicked] = useState<string[]>([])
  const [timeline, setTimeline] = useState(false)
  const dates = fields.filter((f) => f[1])
  const shown = timeline ? dates : fields
  return (
    <Box title={`Filter ${name} with`} ok="Insert" ready={!!picked.length} onOk={() => onInsert(picked, timeline)} onClose={onClose}>
      {dates.length > 0 && <Segmented value={timeline ? 'timeline' : 'slicer'} options={[{ value: 'slicer', label: 'Slicers' }, { value: 'timeline', label: 'Timelines' }]} onChange={(v) => (setTimeline(v === 'timeline'), setPicked([]))} />}
      <div className="pivot-fields">
        {shown.map(([field]) => (
          <Checkbox key={field} label={field} checked={picked.includes(field)} onChange={(on) => setPicked(on ? [...picked, field] : picked.filter((f) => f !== field))} />
        ))}
      </div>
    </Box>
  )
}
